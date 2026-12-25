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
use crate::mail::{MOVE_CHUNK, MailAdapter, MailProgress};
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

    if !resume && now_unix() > plan.expires_at_unix {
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
            | PlanOperation::MailMoveBatch { .. }
            | PlanOperation::MailSaveAttachments { .. } => {
                mail.execute_operation_with(profile, op, &|e| match e {
                    MailProgress::Moved { block, moved, .. } => on_progress(MailProgress::Moved {
                        block: blocks_before + block,
                        blocks: plan_blocks,
                        moved: mails_before + moved,
                        total: plan_mails,
                    }),
                    other => on_progress(other),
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
                plan.status = if succeeded_count > 0 {
                    PlanStatus::PartiallyApplied
                } else {
                    PlanStatus::Failed
                };
                let _ = store.save(&plan);
                results.push(format!("FEHLER bei op {idx}: {err}"));
                let _ = journal.record_apply(
                    &plan.plan_id,
                    profile_name,
                    &plan.plan_hash,
                    false,
                    results,
                );
                return Err(err);
            }
        }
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
