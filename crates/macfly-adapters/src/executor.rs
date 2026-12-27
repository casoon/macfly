use std::collections::HashSet;

use macfly_core::config::ProfileConfig;
use macfly_core::error::MacflyError;
use macfly_core::journal::AuditJournal;
use macfly_core::plan::{
    OperationRecord, PlanOperation, PlanStatus, PlanStore, StoredPlan, now_unix,
    verify_plan_integrity,
};
use serde::Serialize;

use crate::calendar::{CalendarAdapter, RemindersAdapter};
use crate::hygiene::HygieneAdapter;
use crate::mail::{BlockEvent, MOVE_CHUNK, MailAdapter, MailProgress};
use crate::music::MusicAdapter;
use crate::notes::NotesAdapter;
use crate::photos::PhotosAdapter;
use crate::shortcuts::ShortcutsAdapter;

#[derive(Debug, Serialize)]
pub struct ApplyReport {
    pub plan_id: String,
    pub status: PlanStatus,
    pub total_ops: usize,
    pub succeeded_count: usize,
    pub skipped_count: usize,
    pub results: Vec<String>,
}

/// Mails und Blöcke aller `mail_move_batch`-Operationen (für Fortschrittsanzeigen).
pub fn move_totals(ops: &[PlanOperation]) -> (usize, usize) {
    ops.iter().fold((0, 0), |(mails, blocks), op| match op {
        PlanOperation::MailMoveBatch { messages, .. } => (
            mails + messages.len(),
            blocks + messages.len().div_ceil(MOVE_CHUNK),
        ),
        _ => (mails, blocks),
    })
}

/// Hält fest, welche Mails verschoben sind und bei welchen das nach einem Abbruch unklar wäre.
fn record_block(store: &PlanStore, plan: &mut StoredPlan, idx: usize, event: &BlockEvent) {
    let mut unclear = plan.unclear_mails.remove(&idx).unwrap_or_default();
    match event {
        BlockEvent::Started(ids) => {
            unclear.extend(
                ids.iter()
                    .filter(|id| !unclear.contains(id))
                    .cloned()
                    .collect::<Vec<_>>(),
            );
        }
        BlockEvent::Finished { ids, moved } => {
            unclear.retain(|id| !ids.contains(id));
            if !moved.is_empty() {
                plan.moved_mails
                    .entry(idx)
                    .or_default()
                    .extend(moved.iter().cloned());
            }
        }
    }
    if !unclear.is_empty() {
        plan.unclear_mails.insert(idx, unclear);
    }
    let _ = store.save(plan);
}

/// Fügt weitere Fehler an; mehrere gescheiterte Stapel sollen alle in der Meldung stehen.
fn join_errors(earlier: Option<MacflyError>, new: MacflyError) -> MacflyError {
    match earlier {
        None => new,
        Some(MacflyError::ScriptError(first)) => {
            let next = match new {
                MacflyError::ScriptError(text) => text,
                other => other.to_string(),
            };
            MacflyError::ScriptError(format!("{first}\n{next}"))
        }
        Some(first) => first,
    }
}

/// Nennt den Befehl zum Fortsetzen, wenn ein Mail-Stapel nur teilweise lief.
fn with_resume_hint(err: MacflyError, plan: &StoredPlan) -> MacflyError {
    let hint = format!(
        "Fortsetzen mit `macfly plan apply {} --resume`.",
        plan.plan_id
    );
    match err {
        _ if plan.status != PlanStatus::PartiallyApplied => err,
        MacflyError::ScriptError(text) => MacflyError::ScriptError(format!("{text}\n{hint}")),
        MacflyError::MailBusy(text) => MacflyError::MailBusy(format!("{text}. {hint}")),
        other => other,
    }
}

/// Ob nur noch Mail-Stapel folgen; sie sind voneinander unabhängig.
fn only_batches(rest: &[PlanOperation]) -> bool {
    !rest.is_empty()
        && rest
            .iter()
            .all(|op| matches!(op, PlanOperation::MailMoveBatch { .. }))
}

/// Ein begonnener Mail-Stapel kann trotz Fehler Mails verschoben haben: Der Plan gilt dann als
/// teilweise ausgeführt und lässt sich fortsetzen.
fn status_after_failure(plan: &StoredPlan) -> PlanStatus {
    if plan.has_started() {
        PlanStatus::PartiallyApplied
    } else {
        PlanStatus::Failed
    }
}

pub fn apply_approved_plan(
    store: &PlanStore,
    journal: &AuditJournal,
    plan_id: &str,
    profile_name: &str,
    profile: &ProfileConfig,
    timeout_secs: u64,
    resume: bool,
) -> Result<ApplyReport, MacflyError> {
    apply_approved_plan_with_progress(
        store,
        journal,
        plan_id,
        profile_name,
        profile,
        timeout_secs,
        resume,
        &|_| {},
    )
}

/// Wie `apply_approved_plan`; `on_progress` meldet Verschiebe-Blöcke (über alle Operationen des
/// Plans gezählt) und Pausen wegen Auslastung.
#[allow(clippy::too_many_arguments)]
pub fn apply_approved_plan_with_progress(
    store: &PlanStore,
    journal: &AuditJournal,
    plan_id: &str,
    profile_name: &str,
    profile: &ProfileConfig,
    timeout_secs: u64,
    resume: bool,
    on_progress: &dyn Fn(MailProgress),
) -> Result<ApplyReport, MacflyError> {
    let _lock = store.acquire_lock(plan_id)?;
    let mut plan: StoredPlan = store.load(plan_id)?;
    verify_plan_integrity(&plan)?;

    if plan.profile != profile_name {
        return Err(MacflyError::ApprovalError(format!(
            "Plan '{}' wurde für Profil '{}' erstellt, nicht für '{}'",
            plan.plan_id, plan.profile, profile_name
        )));
    }

    let allowed_status = if resume {
        matches!(
            plan.status,
            PlanStatus::Approved | PlanStatus::PartiallyApplied
        )
    } else {
        plan.status == PlanStatus::Approved
    };
    if !allowed_status {
        let hint = if plan.status == PlanStatus::PartiallyApplied {
            format!(
                "Plan '{}' wurde teilweise ausgeführt ({}/{} Operationen). Fortsetzen mit `macfly plan apply {} --resume`.",
                plan.plan_id,
                plan.completed_ops.iter().filter(|r| r.succeeded).count(),
                plan.operations.len(),
                plan.plan_id
            )
        } else {
            format!(
                "Plan '{}' ist nicht freigegeben (aktueller Status: {:?}). Bitte zuerst `macfly plan approve {}` ausführen.",
                plan.plan_id, plan.status, plan.plan_id
            )
        };
        return Err(MacflyError::ApprovalError(hint));
    }

    // Nur ein schon begonnener Plan darf nach Ablauf weiterlaufen; `resume` verlängert keine Freigabe.
    if !plan.has_started() && now_unix() > plan.expires_at_unix {
        return Err(MacflyError::ApprovalError(format!(
            "Freigabe für Plan '{}' ist abgelaufen",
            plan.plan_id
        )));
    }

    let already_done: HashSet<usize> = plan
        .completed_ops
        .iter()
        .filter(|r| r.succeeded)
        .map(|r| r.index)
        .collect();

    let notes = NotesAdapter::new(timeout_secs);
    let mail = MailAdapter::new(timeout_secs);
    let shortcuts = ShortcutsAdapter::new(timeout_secs);
    let reminders = RemindersAdapter::new(timeout_secs);
    let photos = PhotosAdapter::new(timeout_secs);
    let music = MusicAdapter::new(timeout_secs);
    let calendar = CalendarAdapter::new(timeout_secs);
    let hygiene = HygieneAdapter::new(timeout_secs);

    let total_ops = plan.operations.len();
    let mut skipped_count = 0usize;
    let mut succeeded_count = already_done.len();
    let mut results = Vec::new();

    let pending_ops: Vec<PlanOperation> = plan
        .operations
        .iter()
        .enumerate()
        .filter(|(i, _)| !already_done.contains(i))
        .map(|(_, op)| op.clone())
        .collect();
    let (plan_mails, plan_blocks) = move_totals(&pending_ops);
    let (mut mails_before, mut blocks_before) = (0usize, 0usize);

    let mut deferred: Option<MacflyError> = None;
    let mut open_problem: Option<MacflyError> = None;

    for (idx, op) in plan.operations.clone().iter().enumerate() {
        if already_done.contains(&idx) {
            skipped_count += 1;
            results.push(format!("[op {idx}] übersprungen (bereits ausgeführt)"));
            continue;
        }

        let outcome = match op {
            PlanOperation::NotesCreate { .. }
            | PlanOperation::NotesAppend { .. }
            | PlanOperation::NotesMove { .. }
            | PlanOperation::NotesMoveFolderContents { .. }
            | PlanOperation::NotesCreateFolder { .. }
            | PlanOperation::NotesDeleteEmptyFolder { .. } => {
                notes.execute_operation(profile_name, profile, op)
            }
            PlanOperation::MailCreateDraft { .. }
            | PlanOperation::MailMarkRead { .. }
            | PlanOperation::MailMove { .. }
            | PlanOperation::MailFlag { .. }
            | PlanOperation::MailCreateMailbox { .. }
            | PlanOperation::MailSaveAttachments { .. } => {
                mail.execute_operation_with(profile, op, on_progress)
            }
            PlanOperation::MailMoveBatch { .. } => {
                // Nach jedem Block sichern, welche Mails verschoben sind: Bricht der Stapel ab,
                // lässt er sich fortsetzen und zurücknehmen.
                let done = plan.moved_mails.get(&idx).cloned().unwrap_or_default();
                let unclear = plan.unclear_mails.get(&idx).cloned().unwrap_or_default();
                mail.move_batch(
                    profile,
                    op,
                    &done,
                    &unclear,
                    &|e| match e {
                        MailProgress::Moved { block, moved, .. } => {
                            on_progress(MailProgress::Moved {
                                block: blocks_before + block,
                                blocks: plan_blocks,
                                moved: mails_before + moved,
                                total: plan_mails,
                            });
                        }
                        other => on_progress(other),
                    },
                    &mut |event| record_block(store, &mut plan, idx, &event),
                )
                .and_then(|res| match res.problem {
                    None => Ok(res.detail),
                    // Einzelne sperrige Mails halten die übrigen Stapel nicht auf.
                    Some(problem) if only_batches(&plan.operations[idx + 1..]) => {
                        deferred = Some(problem);
                        Ok(res.detail)
                    }
                    Some(problem) => Err(problem),
                })
            }
            PlanOperation::ShortcutsRun { name, input } => {
                shortcuts.run(profile_name, profile, name, input.as_deref())
            }
            PlanOperation::RemindersCreate(_)
            | PlanOperation::RemindersComplete { .. }
            | PlanOperation::RemindersReschedule { .. }
            | PlanOperation::RemindersMove { .. } => reminders.execute_operation(op),
            PlanOperation::CalendarCreateEvent(_)
            | PlanOperation::CalendarUpdateEvent(_)
            | PlanOperation::CalendarDeleteEvent(_) => calendar.execute_operation(op),
            PlanOperation::MusicPlaylistAdd { .. } => music.execute_operation(op),
            PlanOperation::PhotosExport { .. } | PlanOperation::PhotosImport { .. } => {
                photos.execute_operation(profile, op)
            }
            PlanOperation::FilesTrash { .. } => hygiene.execute_operation(profile, op),
        };

        match outcome {
            Ok(msg) => {
                let (m, b) = move_totals(std::slice::from_ref(op));
                mails_before += m;
                blocks_before += b;
                if let Some(problem) = deferred.take() {
                    results.push(format!("FEHLER bei op {idx}: {problem}"));
                    open_problem = Some(join_errors(open_problem.take(), problem));
                    continue;
                }
                succeeded_count += 1;
                plan.completed_ops.push(OperationRecord {
                    index: idx,
                    succeeded: true,
                    message: msg.clone(),
                    executed_at_unix: now_unix(),
                });
                results.push(msg);
                // Zwischenstand sofort persistieren, damit --resume exakt hier ansetzen kann.
                let _ = store.save(&plan);
            }
            Err(err) => {
                results.push(format!("FEHLER bei op {idx}: {err}"));
                open_problem = Some(join_errors(open_problem.take(), err));
                break;
            }
        }
    }

    if let Some(err) = open_problem {
        plan.status = status_after_failure(&plan);
        let _ = store.save(&plan);
        let _ = journal.record_apply(&plan.plan_id, profile_name, &plan.plan_hash, false, results);
        return Err(with_resume_hint(err, &plan));
    }

    plan.status = PlanStatus::Applied;
    plan.applied_at_unix = Some(now_unix());
    store.save(&plan)?;
    journal.record_apply(
        &plan.plan_id,
        profile_name,
        &plan.plan_hash,
        true,
        results.clone(),
    )?;

    Ok(ApplyReport {
        plan_id: plan.plan_id,
        status: plan.status,
        total_ops,
        succeeded_count,
        skipped_count,
        results,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use macfly_core::plan::{MailRef, PlanProposal};

    fn setup(tag: &str, ttl_secs: u64) -> (PlanStore, AuditJournal, ProfileConfig, StoredPlan) {
        let dir = std::env::temp_dir().join(format!("macfly-exec-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = PlanStore::new(dir.join("plans"));
        // Beide Tests enden vor dem ersten Journal-Eintrag.
        let journal = AuditJournal::default_journal();
        let profile = ProfileConfig::default();
        let plan = store
            .create(
                "default",
                &profile,
                PlanProposal {
                    schema_version: "1.0".to_string(),
                    summary: None,
                    operations: vec![PlanOperation::MailMoveBatch {
                        account: "A".to_string(),
                        from_mailbox: "INBOX".to_string(),
                        to_mailbox: "Archiv".to_string(),
                        messages: vec![MailRef {
                            local_id: "1".to_string(),
                            subject: "s".to_string(),
                        }],
                    }],
                },
                ttl_secs,
            )
            .unwrap();
        (store, journal, profile, plan)
    }

    #[test]
    fn resume_does_not_extend_an_expired_approval() {
        let (store, journal, profile, plan) = setup("expired", 600);
        let mut approved = store.approve(&plan.plan_id, &plan.approval_code).unwrap();
        approved.expires_at_unix = 1;
        store.save(&approved).unwrap();
        for resume in [false, true] {
            let err = apply_approved_plan(
                &store,
                &journal,
                &plan.plan_id,
                "default",
                &profile,
                5,
                resume,
            )
            .unwrap_err()
            .to_string();
            assert!(err.contains("abgelaufen"), "{err}");
        }
    }

    #[test]
    fn a_batch_that_moved_mails_counts_as_partially_applied() {
        let (store, _, _, mut plan) = setup("partial", 600);
        assert_eq!(status_after_failure(&plan), PlanStatus::Failed);
        let ids = ["1".to_string(), "2".to_string()];
        // Abgewürgt: Der Ausgang des Blocks ist unklar, der Plan lässt sich fortsetzen.
        record_block(&store, &mut plan, 0, &BlockEvent::Started(&ids));
        assert_eq!(status_after_failure(&plan), PlanStatus::PartiallyApplied);
        assert_eq!(store.load(&plan.plan_id).unwrap().unclear_mails[&0], ids);
        // Zu Ende gelaufen, aber nichts verschoben: Es gibt nichts fortzusetzen.
        let none = BlockEvent::Finished {
            ids: &ids,
            moved: &[],
        };
        record_block(&store, &mut plan, 0, &none);
        assert_eq!(status_after_failure(&plan), PlanStatus::Failed);
        let one = BlockEvent::Finished {
            ids: &ids,
            moved: &ids[..1],
        };
        record_block(&store, &mut plan, 0, &one);
        assert_eq!(status_after_failure(&plan), PlanStatus::PartiallyApplied);
        assert_eq!(store.load(&plan.plan_id).unwrap().moved_mails[&0], ["1"]);
    }

    #[test]
    fn all_failed_batches_are_named() {
        let err = |s: &str| MacflyError::ScriptError(s.to_string());
        let joined = join_errors(Some(join_errors(None, err("a"))), err("b"));
        assert_eq!(joined.to_string(), err("a\nb").to_string());
    }
}
