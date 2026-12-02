//! Sortierregeln für Apple Mail (`mail.rules` im Profil).
//!
//! Die Regeln verändern nichts selbst: `check` zählt nur Treffer, `plan` baut daraus einen
//! `mail_move_batch`-Plan, den ein Mensch freigeben muss.

use std::collections::BTreeSet;

use macfly_core::config::{MailRule, ProfileConfig};
use macfly_core::error::MacflyError;
use macfly_core::model::MailMessageSummary;
use macfly_core::plan::{MailRef, PlanOperation};
use serde::Serialize;

use crate::mail::{ListMailQuery, MailAdapter, age_days, today_days};

/// Treffer einer Regel in einem Postfach.
#[derive(Debug, Clone, Serialize)]
pub struct RuleHit {
    pub rule: String,
    pub account: String,
    pub from_mailbox: String,
    pub to_mailbox: String,
    pub messages: Vec<MailMessageSummary>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RuleReport {
    pub rule: String,
    pub account: String,
    pub from_mailbox: String,
    pub to_mailbox: String,
    pub matched: usize,
    /// Zielpostfach existiert nicht → Regel wird übersprungen.
    pub target_missing: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct RulesOutcome {
    /// Je (Konto, Postfach) wie viele Mails geprüft wurden.
    pub scanned: Vec<(String, String, usize)>,
    pub rules: Vec<RuleReport>,
    #[serde(skip)]
    pub hits: Vec<RuleHit>,
}

/// Prüft die Regeln auf Vollständigkeit; eine Regel ohne Kriterium würde sonst alles verschieben.
pub fn validate_rules(rules: &[MailRule]) -> Result<(), MacflyError> {
    let mut names = BTreeSet::new();
    for r in rules {
        let bad = |msg: &str| MacflyError::PlanError(format!("Mail-Regel '{}': {msg}", r.name));
        if r.name.trim().is_empty() {
            return Err(MacflyError::PlanError("Mail-Regel ohne Namen".to_string()));
        }
        if !names.insert(r.name.to_lowercase()) {
            return Err(bad("Name kommt mehrfach vor"));
        }
        if r.account.trim().is_empty() || r.move_to.trim().is_empty() {
            return Err(bad("`account` und `move_to` sind Pflicht"));
        }
        if r.sender_contains.is_empty()
            && r.subject_contains.is_empty()
            && r.older_than_days.is_none()
        {
            return Err(bad(
                "mindestens ein Kriterium nötig (sender_contains, subject_contains, older_than_days)",
            ));
        }
        if r.sender_contains
            .iter()
            .chain(&r.subject_contains)
            .chain(&r.subject_excludes)
            .any(|t| t.trim().is_empty())
        {
            return Err(bad("leere Suchtexte sind nicht erlaubt"));
        }
        if r.mailbox.eq_ignore_ascii_case(&r.move_to) {
            return Err(bad("Quell- und Zielpostfach sind gleich"));
        }
    }
    Ok(())
}

fn contains_any(haystack: &str, needles: &[String]) -> bool {
    let h = haystack.to_lowercase();
    needles.iter().any(|n| h.contains(&n.to_lowercase()))
}

fn rule_matches(rule: &MailRule, m: &MailMessageSummary, today: i64) -> bool {
    if !rule.sender_contains.is_empty() && !contains_any(&m.sender, &rule.sender_contains) {
        return false;
    }
    if !rule.subject_contains.is_empty() && !contains_any(&m.subject, &rule.subject_contains) {
        return false;
    }
    if contains_any(&m.subject, &rule.subject_excludes) {
        return false;
    }
    if rule.only_read && !m.read {
        return false;
    }
    if let Some(days) = rule.older_than_days {
        let old_enough = m
            .date_received
            .as_deref()
            .and_then(|d| age_days(d, today))
            .is_some_and(|a| a >= days);
        if !old_enough {
            return false;
        }
    }
    true
}

/// Ordnet jede Mail der ersten passenden Regel zu. Markierte Mails bleiben immer liegen.
pub fn match_rules(
    rules: &[MailRule],
    account: &str,
    mailbox: &str,
    messages: &[MailMessageSummary],
    today: i64,
) -> Vec<RuleHit> {
    let mut hits: Vec<RuleHit> = rules
        .iter()
        .filter(|r| {
            r.account.eq_ignore_ascii_case(account) && r.mailbox.eq_ignore_ascii_case(mailbox)
        })
        .map(|r| RuleHit {
            rule: r.name.clone(),
            account: r.account.clone(),
            from_mailbox: r.mailbox.clone(),
            to_mailbox: r.move_to.clone(),
            messages: Vec::new(),
        })
        .collect();
    let applicable: Vec<&MailRule> = rules
        .iter()
        .filter(|r| {
            r.account.eq_ignore_ascii_case(account) && r.mailbox.eq_ignore_ascii_case(mailbox)
        })
        .collect();

    for m in messages.iter().filter(|m| !m.flagged) {
        if let Some(i) = applicable.iter().position(|r| rule_matches(r, m, today)) {
            hits[i].messages.push(m.clone());
        }
    }
    hits
}

/// Wendet alle Regeln des Profils lesend an (kein Verschieben).
pub fn evaluate(
    adapter: &MailAdapter,
    profile_name: &str,
    profile: &ProfileConfig,
    scan_limit: usize,
) -> Result<RulesOutcome, MacflyError> {
    let rules = &profile.mail.rules;
    if rules.is_empty() {
        return Err(MacflyError::PlanError(
            "Keine Mail-Regeln im Profil (`mail.rules` in der config.json)".to_string(),
        ));
    }
    validate_rules(rules)?;

    let overview = adapter.overview(profile_name, profile)?;
    let target_exists = |account: &str, mailbox: &str| {
        overview.mailboxes.iter().any(|b| {
            b.account.eq_ignore_ascii_case(account) && b.name.eq_ignore_ascii_case(mailbox)
        })
    };

    let sources: BTreeSet<(String, String)> = rules
        .iter()
        .map(|r| (r.account.clone(), r.mailbox.clone()))
        .collect();

    let today = today_days();
    let mut scanned = Vec::new();
    let mut hits: Vec<RuleHit> = Vec::new();
    for (account, mailbox) in &sources {
        let res = adapter.list(
            profile_name,
            profile,
            &ListMailQuery {
                account: Some(account.clone()),
                mailbox: Some(mailbox.clone()),
                unread_only: false,
                query: None,
                limit: scan_limit,
                scan_limit,
            },
        )?;
        scanned.push((account.clone(), mailbox.clone(), res.messages.len()));
        hits.extend(match_rules(rules, account, mailbox, &res.messages, today));
    }

    let mut reports = Vec::new();
    for h in &mut hits {
        let target_missing = !target_exists(&h.account, &h.to_mailbox);
        reports.push(RuleReport {
            rule: h.rule.clone(),
            account: h.account.clone(),
            from_mailbox: h.from_mailbox.clone(),
            to_mailbox: h.to_mailbox.clone(),
            matched: h.messages.len(),
            target_missing,
        });
        if target_missing {
            h.messages.clear();
        }
    }
    hits.retain(|h| !h.messages.is_empty());

    Ok(RulesOutcome {
        scanned,
        rules: reports,
        hits,
    })
}

/// Baut aus den Treffern je Regel eine `mail_move_batch`-Operation.
pub fn to_operations(hits: &[RuleHit]) -> Vec<PlanOperation> {
    hits.iter()
        .map(|h| PlanOperation::MailMoveBatch {
            account: h.account.clone(),
            from_mailbox: h.from_mailbox.clone(),
            to_mailbox: h.to_mailbox.clone(),
            messages: h
                .messages
                .iter()
                .map(|m| MailRef {
                    local_id: m.local_id.clone(),
                    subject: m.subject.clone(),
                })
                .collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::days_from_civil;

    fn rule(name: &str, sender: &[&str]) -> MailRule {
        MailRule {
            name: name.to_string(),
            account: "iCloud".to_string(),
            mailbox: "INBOX".to_string(),
            sender_contains: sender.iter().map(|s| s.to_string()).collect(),
            subject_contains: vec![],
            subject_excludes: vec![],
            older_than_days: None,
            only_read: false,
            move_to: "Benachrichtigungen".to_string(),
        }
    }

    fn msg(id: &str, sender: &str, date: &str, read: bool, flagged: bool) -> MailMessageSummary {
        MailMessageSummary {
            id: format!("mail:{id}"),
            local_id: id.to_string(),
            rfc_message_id: None,
            account: "iCloud".to_string(),
            mailbox: "INBOX".to_string(),
            subject: format!("Betreff {id}"),
            sender: sender.to_string(),
            date_received: Some(date.to_string()),
            read,
            flagged,
        }
    }

    #[test]
    fn first_matching_rule_wins_and_flagged_stay() {
        let rules = vec![
            rule("gh", &["github.com"]),
            rule("alles-npm", &["github", "npm"]),
        ];
        let today = days_from_civil(2026, 12, 2);
        let msgs = vec![
            msg(
                "1",
                "GitHub <notifications@github.com>",
                "2026-12-01T10:00:00Z",
                false,
                false,
            ),
            msg(
                "2",
                "npm <support@npmjs.com>",
                "2026-12-01T10:00:00Z",
                false,
                false,
            ),
            msg(
                "3",
                "GitHub <notifications@github.com>",
                "2026-12-01T10:00:00Z",
                false,
                true,
            ),
            msg(
                "4",
                "Spiegel <a@spiegel.de>",
                "2026-12-01T10:00:00Z",
                false,
                false,
            ),
        ];
        let hits = match_rules(&rules, "iCloud", "INBOX", &msgs, today);
        assert_eq!(hits[0].messages.len(), 1);
        assert_eq!(hits[0].messages[0].local_id, "1");
        assert_eq!(hits[1].messages.len(), 1);
        assert_eq!(hits[1].messages[0].local_id, "2");
    }

    #[test]
    fn age_and_read_criteria_combine() {
        let mut r = rule("alt", &["github.com"]);
        r.older_than_days = Some(30);
        r.only_read = true;
        let today = days_from_civil(2026, 12, 2);
        let msgs = vec![
            msg("1", "x@github.com", "2026-10-01T10:00:00Z", true, false),
            msg("2", "x@github.com", "2026-10-01T10:00:00Z", false, false),
            msg("3", "x@github.com", "2026-12-01T10:00:00Z", true, false),
            MailMessageSummary {
                date_received: None,
                ..msg("4", "x@github.com", "", true, false)
            },
        ];
        let hits = match_rules(&[r], "iCloud", "INBOX", &msgs, today);
        let ids: Vec<_> = hits[0]
            .messages
            .iter()
            .map(|m| m.local_id.as_str())
            .collect();
        assert_eq!(ids, ["1"]);
    }

    #[test]
    fn excluded_subjects_stay_in_the_inbox() {
        let mut r = rule("gh", &["github.com"]);
        r.subject_excludes = vec!["run failed".to_string()];
        let today = days_from_civil(2026, 12, 2);
        let mut failed = msg("1", "x@github.com", "2026-12-01T10:00:00Z", false, false);
        failed.subject = "[repo] Run failed: CI".to_string();
        let ok = msg("2", "x@github.com", "2026-12-01T10:00:00Z", false, false);
        let hits = match_rules(&[r], "iCloud", "INBOX", &[failed, ok], today);
        let ids: Vec<_> = hits[0]
            .messages
            .iter()
            .map(|m| m.local_id.as_str())
            .collect();
        assert_eq!(ids, ["2"]);
    }

    #[test]
    fn rules_for_other_account_or_mailbox_are_ignored() {
        let r = rule("gh", &["github.com"]);
        let today = days_from_civil(2026, 12, 2);
        let msgs = vec![msg(
            "1",
            "x@github.com",
            "2026-12-01T10:00:00Z",
            false,
            false,
        )];
        assert!(match_rules(std::slice::from_ref(&r), "Google", "INBOX", &msgs, today).is_empty());
        assert!(match_rules(&[r], "iCloud", "Junk", &msgs, today).is_empty());
    }

    #[test]
    fn validation_rejects_unsafe_rules() {
        assert!(validate_rules(&[rule("ok", &["github.com"])]).is_ok());
        assert!(validate_rules(&[rule("leer", &[])]).is_err());
        assert!(validate_rules(&[rule("a", &["x"]), rule("A", &["y"])]).is_err());
        assert!(validate_rules(&[rule("blank", &[" "])]).is_err());
        let mut same = rule("gleich", &["x"]);
        same.move_to = "inbox".to_string();
        assert!(validate_rules(&[same]).is_err());
    }

    #[test]
    fn operations_carry_subject_as_check() {
        let hits = vec![RuleHit {
            rule: "gh".to_string(),
            account: "iCloud".to_string(),
            from_mailbox: "INBOX".to_string(),
            to_mailbox: "Benachrichtigungen".to_string(),
            messages: vec![msg(
                "1",
                "x@github.com",
                "2026-12-01T10:00:00Z",
                false,
                false,
            )],
        }];
        match &to_operations(&hits)[0] {
            PlanOperation::MailMoveBatch { messages, .. } => {
                assert_eq!(messages[0].subject, "Betreff 1");
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}
