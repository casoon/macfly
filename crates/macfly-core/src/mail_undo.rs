//! Rückgängig machen von Mail-Regel-Läufen.
//!
//! `mail rules plan/run` legt zu jedem Plan eine Aufzeichnung an: pro Verschiebung Konto,
//! Quell- und Zielpostfach sowie je Mail lokale ID, Betreff und RFC-Message-ID. Die lokale ID
//! kann sich beim Verschieben ändern (IMAP), deshalb sucht `mail rules undo` die Mails im
//! Zielpostfach über die RFC-Message-ID wieder und baut daraus einen normalen
//! `mail_move_batch`-Plan zurück. Der braucht die übliche Freigabe.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::data_dir;
use crate::error::MacflyError;
use crate::model::MailMessageSummary;
use crate::plan::{MailRef, PlanOperation, ensure_private_dir, write_private_file};

/// Zusammenfassung (und damit Erkennungsmerkmal) von Rückgängig-Plänen. Die automatische
/// Freigabe durch vertraute Regeln lehnt Pläne mit diesem Präfix ab.
pub const UNDO_SUMMARY_PREFIX: &str = "Mail-Regeln rückgängig:";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MovedMail {
    pub local_id: String,
    pub subject: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rfc_message_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveRecord {
    pub account: String,
    pub from_mailbox: String,
    pub to_mailbox: String,
    pub messages: Vec<MovedMail>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailRunRecord {
    pub plan_id: String,
    pub profile: String,
    pub created_at_unix: u64,
    pub moves: Vec<MoveRecord>,
    /// Rückgängig-Plan, der zu diesem Lauf angelegt wurde.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo_plan_id: Option<String>,
}

impl MailRunRecord {
    /// Aufzeichnung aus den `mail_move_batch`-Operationen eines Plans; `lookup` liefert zu
    /// (Konto, Postfach, lokale ID) die Mail, falls bekannt (für die RFC-Message-ID).
    pub fn from_operations(
        plan_id: &str,
        profile: &str,
        created_at_unix: u64,
        operations: &[PlanOperation],
        lookup: impl Fn(&str, &str, &str) -> Option<String>,
    ) -> Self {
        let moves = operations
            .iter()
            .filter_map(|op| match op {
                PlanOperation::MailMoveBatch {
                    account,
                    from_mailbox,
                    to_mailbox,
                    messages,
                } => Some(MoveRecord {
                    account: account.clone(),
                    from_mailbox: from_mailbox.clone(),
                    to_mailbox: to_mailbox.clone(),
                    messages: messages
                        .iter()
                        .map(|m| MovedMail {
                            local_id: m.local_id.clone(),
                            subject: m.subject.clone(),
                            rfc_message_id: lookup(account, from_mailbox, &m.local_id),
                        })
                        .collect(),
                }),
                _ => None,
            })
            .collect();
        Self {
            plan_id: plan_id.to_string(),
            profile: profile.to_string(),
            created_at_unix,
            moves,
            undo_plan_id: None,
        }
    }
}

/// Ergebnis von [`build_undo`].
#[derive(Debug)]
pub struct UndoBuild {
    pub operations: Vec<PlanOperation>,
    pub found: usize,
    /// Mails, die im Zielpostfach nicht mehr gefunden wurden (bleiben, wo sie sind).
    pub missing: usize,
}

/// Baut die Rück-Operationen. `listed` liefert die Mails eines Postfachs (Konto, Postfach).
pub fn build_undo(
    record: &MailRunRecord,
    listed: impl Fn(&str, &str) -> Vec<MailMessageSummary>,
) -> UndoBuild {
    let mut operations = Vec::new();
    let (mut found, mut missing) = (0, 0);
    for mv in &record.moves {
        let current = listed(&mv.account, &mv.to_mailbox);
        let mut refs = Vec::new();
        for m in &mv.messages {
            let hit = match &m.rfc_message_id {
                Some(rfc) => current
                    .iter()
                    .find(|c| c.rfc_message_id.as_deref() == Some(rfc.as_str())),
                None => current
                    .iter()
                    .find(|c| c.local_id == m.local_id && c.subject == m.subject),
            };
            match hit {
                Some(c) => {
                    refs.push(MailRef {
                        local_id: c.local_id.clone(),
                        subject: c.subject.clone(),
                    });
                    found += 1;
                }
                None => missing += 1,
            }
        }
        if !refs.is_empty() {
            operations.push(PlanOperation::MailMoveBatch {
                account: mv.account.clone(),
                from_mailbox: mv.to_mailbox.clone(),
                to_mailbox: mv.from_mailbox.clone(),
                messages: refs,
            });
        }
    }
    UndoBuild {
        operations,
        found,
        missing,
    }
}

fn undo_dir() -> PathBuf {
    data_dir().join("mail-undo")
}

fn record_path(dir: &Path, plan_id: &str) -> Result<PathBuf, MacflyError> {
    if plan_id.is_empty()
        || !plan_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(MacflyError::PlanError(format!(
            "Ungültige Plan-ID '{plan_id}'"
        )));
    }
    Ok(dir.join(format!("{plan_id}.json")))
}

pub fn save(record: &MailRunRecord) -> Result<(), MacflyError> {
    save_to(&undo_dir(), record)
}

pub fn load(plan_id: &str) -> Result<Option<MailRunRecord>, MacflyError> {
    load_from(&undo_dir(), plan_id)
}

/// Alle Aufzeichnungen eines Profils, neueste zuerst.
pub fn list(profile: &str) -> Result<Vec<MailRunRecord>, MacflyError> {
    list_in(&undo_dir(), profile)
}

fn save_to(dir: &Path, record: &MailRunRecord) -> Result<(), MacflyError> {
    ensure_private_dir(dir)?;
    write_private_file(
        &record_path(dir, &record.plan_id)?,
        &serde_json::to_string_pretty(record)?,
    )
}

fn load_from(dir: &Path, plan_id: &str) -> Result<Option<MailRunRecord>, MacflyError> {
    let path = record_path(dir, plan_id)?;
    if !path.exists() {
        return Ok(None);
    }
    Ok(Some(serde_json::from_str(&fs::read_to_string(path)?)?))
}

fn list_in(dir: &Path, profile: &str) -> Result<Vec<MailRunRecord>, MacflyError> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut all = Vec::new();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        if let Ok(rec) = serde_json::from_str::<MailRunRecord>(&fs::read_to_string(&path)?)
            && rec.profile == profile
        {
            all.push(rec);
        }
    }
    all.sort_by_key(|r| std::cmp::Reverse(r.created_at_unix));
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(local_id: &str, subject: &str, rfc: &str, mailbox: &str) -> MailMessageSummary {
        MailMessageSummary {
            id: format!("mail:iCloud:{local_id}"),
            local_id: local_id.to_string(),
            rfc_message_id: Some(rfc.to_string()),
            account: "iCloud".to_string(),
            mailbox: mailbox.to_string(),
            subject: subject.to_string(),
            sender: "a@x.de".to_string(),
            date_received: None,
            read: true,
            flagged: false,
            has_unsubscribe: None,
        }
    }

    fn ops() -> Vec<PlanOperation> {
        vec![PlanOperation::MailMoveBatch {
            account: "iCloud".to_string(),
            from_mailbox: "INBOX".to_string(),
            to_mailbox: "Newsletter".to_string(),
            messages: vec![
                MailRef {
                    local_id: "1".to_string(),
                    subject: "A".to_string(),
                },
                MailRef {
                    local_id: "2".to_string(),
                    subject: "B".to_string(),
                },
            ],
        }]
    }

    #[test]
    fn record_round_trips_and_keeps_message_ids() {
        let dir = std::env::temp_dir().join(format!("macfly-undo-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let rec = MailRunRecord::from_operations("plan-1-abc", "default", 5, &ops(), |_, _, id| {
            Some(format!("<{id}@x>"))
        });
        assert_eq!(
            rec.moves[0].messages[1].rfc_message_id.as_deref(),
            Some("<2@x>")
        );
        save_to(&dir, &rec).unwrap();
        assert_eq!(load_from(&dir, "plan-1-abc").unwrap(), Some(rec.clone()));
        assert!(load_from(&dir, "plan-2").unwrap().is_none());
        assert!(load_from(&dir, "../evil").is_err());
        assert_eq!(list_in(&dir, "default").unwrap(), vec![rec]);
        assert!(list_in(&dir, "other").unwrap().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn undo_reverses_direction_and_resolves_changed_ids() {
        let rec = MailRunRecord::from_operations("p", "default", 1, &ops(), |_, _, id| {
            Some(format!("<{id}@x>"))
        });
        // Mail 1 hat im Ziel eine neue ID, Mail 2 ist nicht mehr da.
        let built = build_undo(&rec, |acc, mb| {
            assert_eq!((acc, mb), ("iCloud", "Newsletter"));
            vec![summary("900", "A", "<1@x>", "Newsletter")]
        });
        assert_eq!((built.found, built.missing), (1, 1));
        match &built.operations[0] {
            PlanOperation::MailMoveBatch {
                from_mailbox,
                to_mailbox,
                messages,
                ..
            } => {
                assert_eq!(from_mailbox, "Newsletter");
                assert_eq!(to_mailbox, "INBOX");
                assert_eq!(messages.len(), 1);
                assert_eq!(messages[0].local_id, "900");
            }
            _ => panic!("expected mail_move_batch"),
        }
        let none = build_undo(&rec, |_, _| Vec::new());
        assert!(none.operations.is_empty());
        assert_eq!(none.missing, 2);
    }

    #[test]
    fn undo_without_rfc_id_needs_id_and_subject_to_match() {
        let rec = MailRunRecord::from_operations("p", "default", 1, &ops(), |_, _, _| None);
        let built = build_undo(&rec, |_, _| {
            vec![
                summary("1", "A", "<x>", "Newsletter"),
                summary("2", "anderer Betreff", "<y>", "Newsletter"),
            ]
        });
        assert_eq!((built.found, built.missing), (1, 1));
    }
}
