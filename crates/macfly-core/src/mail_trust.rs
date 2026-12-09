//! Vertrauen in einen Mail-Regelsatz.
//!
//! Ein Mensch vertraut dem Regelsatz einmal im Terminal (`macfly mail rules trust`).
//! Gespeichert wird ein Hash aus Profil und Regeln. Solange er stimmt, darf die geplante
//! Aufgabe Verschiebe-Pläne aus genau diesen Regeln selbst freigeben. Jede Änderung an den
//! Regeln (Absender, Ausnahmen, Zielordner, Alter …) macht den Hash ungültig.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::{MailRule, data_dir};
use crate::error::MacflyError;
use crate::model::compute_sha256_hex;
use crate::plan::{ensure_private_dir, write_private_file};

/// Standard-Obergrenze: so viele Mails darf ein automatisch freigegebener Plan höchstens verschieben.
pub const DEFAULT_MAX_MAILS: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailRulesTrust {
    pub profile: String,
    pub rules_hash: String,
    pub max_mails: usize,
    pub trusted_at_unix: u64,
    /// Die Regeln zum Zeitpunkt des Vertrauens, damit `trust` später zeigen kann, was sich geändert hat.
    #[serde(default)]
    pub rules: Vec<MailRule>,
}

/// Hash über Profilname und alle Regeln (Reihenfolge zählt: die erste passende Regel gewinnt).
pub fn rules_hash(profile_name: &str, rules: &[MailRule]) -> Result<String, MacflyError> {
    let canonical = serde_json::to_string(rules)?;
    Ok(format!(
        "sha256:{}",
        compute_sha256_hex(&format!("mail-rules\n{profile_name}\n{canonical}"))
    ))
}

impl MailRulesTrust {
    pub fn matches(&self, profile_name: &str, rules: &[MailRule]) -> bool {
        self.profile == profile_name
            && rules_hash(profile_name, rules).is_ok_and(|h| h == self.rules_hash)
    }
}

/// Unterschied zwischen dem zuletzt vertrauten und dem aktuellen Regelsatz (Vergleich nach Name).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct RuleChanges {
    /// Neue oder geänderte Regeln.
    pub added_or_changed: Vec<String>,
    /// Regeln, die es nicht mehr gibt.
    pub removed: Vec<String>,
}

pub fn rule_changes(previous: &[MailRule], current: &[MailRule]) -> RuleChanges {
    let added_or_changed = current
        .iter()
        .filter(|r| previous.iter().find(|p| p.name == r.name) != Some(*r))
        .map(|r| r.name.clone())
        .collect();
    let removed = previous
        .iter()
        .filter(|p| !current.iter().any(|r| r.name == p.name))
        .map(|p| p.name.clone())
        .collect();
    RuleChanges {
        added_or_changed,
        removed,
    }
}

fn trust_dir() -> PathBuf {
    data_dir().join("trust")
}

fn trust_path(dir: &Path, profile_name: &str) -> PathBuf {
    let safe: String = profile_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    dir.join(format!("mail-rules-{safe}.json"))
}

pub fn load(profile_name: &str) -> Result<Option<MailRulesTrust>, MacflyError> {
    load_from(&trust_dir(), profile_name)
}

pub fn save(trust: &MailRulesTrust) -> Result<(), MacflyError> {
    save_to(&trust_dir(), trust)
}

/// Entzieht das Vertrauen; `true`, wenn eines vorhanden war.
pub fn revoke(profile_name: &str) -> Result<bool, MacflyError> {
    revoke_in(&trust_dir(), profile_name)
}

fn load_from(dir: &Path, profile_name: &str) -> Result<Option<MailRulesTrust>, MacflyError> {
    let path = trust_path(dir, profile_name);
    if !path.exists() {
        return Ok(None);
    }
    Ok(Some(serde_json::from_str(&fs::read_to_string(path)?)?))
}

fn save_to(dir: &Path, trust: &MailRulesTrust) -> Result<(), MacflyError> {
    ensure_private_dir(dir)?;
    write_private_file(
        &trust_path(dir, &trust.profile),
        &serde_json::to_string_pretty(trust)?,
    )
}

fn revoke_in(dir: &Path, profile_name: &str) -> Result<bool, MacflyError> {
    let path = trust_path(dir, profile_name);
    if !path.exists() {
        return Ok(false);
    }
    fs::remove_file(path)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(name: &str, sender: &str, to: &str) -> MailRule {
        MailRule {
            name: name.to_string(),
            account: "iCloud".to_string(),
            mailbox: "INBOX".to_string(),
            sender_contains: vec![sender.to_string()],
            subject_contains: vec![],
            subject_excludes: vec![],
            older_than_days: None,
            only_read: false,
            list_unsubscribe: None,
            move_to: to.to_string(),
        }
    }

    #[test]
    fn any_change_to_the_rules_breaks_the_trust() {
        let rules = vec![rule("gh", "@github.com", "Benachrichtigungen")];
        let trust = MailRulesTrust {
            profile: "default".to_string(),
            rules_hash: rules_hash("default", &rules).unwrap(),
            max_mails: 200,
            trusted_at_unix: 1,
            rules: rules.clone(),
        };
        assert!(trust.matches("default", &rules));
        assert!(!trust.matches("other", &rules));
        let mut changed = rules.clone();
        changed[0].move_to = "Archive".to_string();
        assert!(!trust.matches("default", &changed));
        let mut widened = rules.clone();
        widened[0].sender_contains.push("@gmail.com".to_string());
        assert!(!trust.matches("default", &widened));
        let mut more = rules.clone();
        more.push(rule("x", "y", "Z"));
        assert!(!trust.matches("default", &more));
    }

    #[test]
    fn rule_changes_lists_new_changed_and_removed_rules() {
        let old = vec![
            rule("a", "@a.de", "X"),
            rule("b", "@b.de", "Y"),
            rule("c", "@c.de", "Z"),
        ];
        let mut new = vec![rule("a", "@a.de", "X"), rule("b", "@b.de", "Other")];
        new.push(rule("d", "@d.de", "Z"));
        let ch = rule_changes(&old, &new);
        assert_eq!(ch.added_or_changed, vec!["b", "d"]);
        assert_eq!(ch.removed, vec!["c"]);
        assert_eq!(rule_changes(&new, &new), RuleChanges::default());
    }

    #[test]
    fn trust_round_trips_and_can_be_revoked() {
        let dir = std::env::temp_dir().join(format!("macfly-trust-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        assert!(load_from(&dir, "default").unwrap().is_none());
        let t = MailRulesTrust {
            profile: "default".to_string(),
            rules_hash: "sha256:abc".to_string(),
            max_mails: 50,
            trusted_at_unix: 7,
            rules: Vec::new(),
        };
        save_to(&dir, &t).unwrap();
        assert_eq!(load_from(&dir, "default").unwrap(), Some(t));
        assert!(revoke_in(&dir, "default").unwrap());
        assert!(!revoke_in(&dir, "default").unwrap());
        let _ = fs::remove_dir_all(&dir);
    }
}
