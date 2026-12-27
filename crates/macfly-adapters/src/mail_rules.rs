//! Sortierregeln für Apple Mail (`mail.rules` im Profil).
//!
//! Die Regeln verändern nichts selbst: `check` zählt nur Treffer, `plan` baut daraus einen
//! `mail_move_batch`-Plan, den ein Mensch freigeben muss.

use std::collections::{BTreeSet, HashMap};

use macfly_core::config::{MailRule, MailScopeConfig, ProfileConfig};
use macfly_core::error::MacflyError;
use macfly_core::model::MailMessageSummary;
use macfly_core::names::{fold, same_name};
use macfly_core::plan::{MailRef, PlanOperation};
use serde::Serialize;

use crate::mail::{
    ListMailQuery, MailAdapter, MailProgress, ScanOptions, age_days, require_readable, today_days,
};
use crate::pacing::{Pacing, wait_until_calm};

/// Treffer einer Regel in einem Postfach.
#[derive(Debug, Clone, Serialize)]
pub struct RuleHit {
    pub rule: String,
    pub account: String,
    pub from_mailbox: String,
    pub to_mailbox: String,
    pub messages: Vec<MailMessageSummary>,
    /// Mails, die die Regel getroffen hätte, die aber geschützt sind (bleiben liegen).
    pub protected: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct RuleReport {
    pub rule: String,
    pub account: String,
    pub from_mailbox: String,
    pub to_mailbox: String,
    pub matched: usize,
    /// Geschützte Mails (`mail.protect_senders`/`protect_subjects`), die die Regel sonst getroffen hätte.
    pub protected: usize,
    /// Zielpostfach existiert nicht → Regel wird übersprungen.
    pub target_missing: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct RulesOutcome {
    /// Je (Konto, Postfach) wie viele Mails geprüft wurden.
    pub scanned: Vec<(String, String, usize)>,
    /// Postfächer, die Mail nicht lesen konnte (`Konto/Postfach`); ihre Regeln liefen nicht.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unreadable: Vec<String>,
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
            && r.list_unsubscribe.is_none()
        {
            return Err(bad(
                "mindestens ein Kriterium nötig (sender_contains, subject_contains, older_than_days, list_unsubscribe)",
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
        if same_name(&r.mailbox, &r.move_to) {
            return Err(bad("Quell- und Zielpostfach sind gleich"));
        }
    }
    Ok(())
}

fn contains_any(haystack: &str, needles: &[String]) -> bool {
    let h = fold(haystack);
    needles.iter().any(|n| h.contains(&fold(n)))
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
    if let Some(want) = rule.list_unsubscribe
        && m.has_unsubscribe != Some(want)
    {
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

/// Geschützt: Absender oder Betreff passt auf `mail.protect_senders`/`protect_subjects`.
pub fn is_protected(scope: &MailScopeConfig, m: &MailMessageSummary) -> bool {
    contains_any(&m.sender, &scope.protect_senders)
        || contains_any(&m.subject, &scope.protect_subjects)
}

/// Ordnet jede Mail der ersten passenden Regel zu. Markierte und geschützte Mails bleiben immer liegen.
pub fn match_rules(
    rules: &[MailRule],
    scope: &MailScopeConfig,
    account: &str,
    mailbox: &str,
    messages: &[MailMessageSummary],
    today: i64,
) -> Vec<RuleHit> {
    let mut hits: Vec<RuleHit> = rules
        .iter()
        .filter(|r| same_name(&r.account, account) && same_name(&r.mailbox, mailbox))
        .map(|r| RuleHit {
            rule: r.name.clone(),
            account: r.account.clone(),
            from_mailbox: r.mailbox.clone(),
            to_mailbox: r.move_to.clone(),
            messages: Vec::new(),
            protected: 0,
        })
        .collect();
    let applicable: Vec<&MailRule> = rules
        .iter()
        .filter(|r| same_name(&r.account, account) && same_name(&r.mailbox, mailbox))
        .collect();

    for m in messages.iter().filter(|m| !m.flagged) {
        if let Some(i) = applicable.iter().position(|r| rule_matches(r, m, today)) {
            if is_protected(scope, m) {
                hits[i].protected += 1;
            } else {
                hits[i].messages.push(m.clone());
            }
        }
    }
    hits
}

/// Mails je Einzelabruf beim Nachladen von Message-ID und Header.
const ENRICH_CHUNK: usize = 200;

/// Wartet auf Ruhe (siehe `mail.pacing`); zu lange Auslastung ergibt `MailBusy` (kein Fehlschlag des Laufs).
fn calm(pacing: &Pacing, on_progress: &dyn Fn(MailProgress)) -> Result<(), MacflyError> {
    wait_until_calm(pacing, &|e| on_progress(MailProgress::Pacing(e))).or_busy()
}

/// Liest für ausgewählte Mails Message-ID (und optional den Header) einzeln nach und trägt sie in
/// `messages` ein. Zurück kommt das Postfach, falls Mail es dabei nicht lesen konnte.
#[allow(clippy::too_many_arguments)]
fn enrich(
    adapter: &MailAdapter,
    profile_name: &str,
    profile: &ProfileConfig,
    pacing: &Pacing,
    on_progress: &dyn Fn(MailProgress),
    account: &str,
    mailbox: &str,
    with_unsubscribe: bool,
    wanted: &[String],
    messages: &mut [MailMessageSummary],
) -> Result<Vec<String>, MacflyError> {
    for chunk in wanted.chunks(ENRICH_CHUNK) {
        calm(pacing, on_progress)?;
        let res = adapter.list_with(
            profile_name,
            profile,
            &ListMailQuery {
                account: Some(account.to_string()),
                mailbox: Some(mailbox.to_string()),
                unread_only: false,
                query: None,
                limit: chunk.len(),
                scan_limit: chunk.len(),
                with_unsubscribe,
            },
            &ScanOptions {
                skip_message_id: false,
                only_ids: chunk.to_vec(),
            },
        )?;
        if !res.unreadable_mailboxes.is_empty() {
            return Ok(res.unreadable_mailboxes);
        }
        let by_id: HashMap<String, MailMessageSummary> = res
            .messages
            .into_iter()
            .map(|m| (m.local_id.clone(), m))
            .collect();
        for m in messages.iter_mut() {
            if let Some(full) = by_id.get(&m.local_id) {
                m.id = full.id.clone();
                m.rfc_message_id = full.rfc_message_id.clone();
                if with_unsubscribe {
                    m.has_unsubscribe = full.has_unsubscribe;
                }
            }
        }
    }
    Ok(Vec::new())
}

/// Mails, die eine Regel treffen könnten, sobald die Header-Prüfung (`list_unsubscribe`) bestanden ist.
fn unsubscribe_candidates(
    rules: &[MailRule],
    account: &str,
    mailbox: &str,
    messages: &[MailMessageSummary],
    today: i64,
) -> Vec<String> {
    let relaxed: Vec<MailRule> = rules
        .iter()
        .filter(|r| same_name(&r.account, account) && same_name(&r.mailbox, mailbox))
        .map(|r| MailRule {
            list_unsubscribe: None,
            ..r.clone()
        })
        .collect();
    messages
        .iter()
        .filter(|m| !m.flagged && relaxed.iter().any(|r| rule_matches(r, m, today)))
        .map(|m| m.local_id.clone())
        .collect()
}

/// Ließ sich der Header einer Mail nicht lesen, bleibt sie liegen: Sonst griffe eine spätere Regel.
fn drop_unknown_headers(messages: &mut Vec<MailMessageSummary>, wanted: &[String]) {
    messages.retain(|m| m.has_unsubscribe.is_some() || !wanted.contains(&m.local_id));
}

/// Wendet alle Regeln des Profils lesend an (kein Verschieben).
///
/// Der Scan liest Spalten des ganzen Postfachs; Message-ID und List-Unsubscribe-Header werden nur
/// für Kandidaten bzw. Treffer einzeln nachgeladen (`with_rfc_ids`: für Pläne und Undo nötig).
pub fn evaluate(
    adapter: &MailAdapter,
    profile_name: &str,
    profile: &ProfileConfig,
    scan_limit: usize,
    with_rfc_ids: bool,
    on_progress: &dyn Fn(MailProgress),
) -> Result<RulesOutcome, MacflyError> {
    let rules = &profile.mail.rules;
    if rules.is_empty() {
        return Err(MacflyError::PlanError(
            "Keine Mail-Regeln im Profil (`mail.rules` in der config.json)".to_string(),
        ));
    }
    validate_rules(rules)?;

    let pacing = Pacing::from(&profile.mail.pacing);
    calm(&pacing, on_progress)?;
    let overview = adapter.overview(profile_name, profile)?;
    // Mail speichert Umlaute oft zerlegt (a + U+0308), die Config meist zusammengesetzt (ä).
    // Verglichen wird daher normalisiert; verschoben wird mit dem Namen, den Mail kennt.
    let find_mailbox = |account: &str, mailbox: &str| {
        overview
            .mailboxes
            .iter()
            .find(|b| same_name(&b.account, account) && same_name(&b.name, mailbox))
            .map(|b| b.name.clone())
    };

    let with_unsubscribe = rules.iter().any(|r| r.list_unsubscribe.is_some());
    let sources: BTreeSet<(String, String)> = rules
        .iter()
        .map(|r| (r.account.clone(), r.mailbox.clone()))
        .collect();

    let today = today_days();
    let mut scanned = Vec::new();
    let mut unreadable = Vec::new();
    let mut hits: Vec<RuleHit> = Vec::new();
    for (account, mailbox) in &sources {
        calm(&pacing, on_progress)?;
        on_progress(MailProgress::Scanning {
            account: account.clone(),
            mailbox: mailbox.clone(),
        });
        let mut res = adapter.list_with(
            profile_name,
            profile,
            &ListMailQuery {
                account: Some(account.clone()),
                mailbox: Some(mailbox.clone()),
                unread_only: false,
                query: None,
                limit: scan_limit,
                scan_limit,
                with_unsubscribe: false,
            },
            &ScanOptions {
                skip_message_id: true,
                only_ids: Vec::new(),
            },
        )?;
        // Ein gestörtes Konto hält die übrigen nicht auf.
        if res.messages.is_empty() && !res.unreadable_mailboxes.is_empty() {
            unreadable.append(&mut res.unreadable_mailboxes);
            continue;
        }
        // Ohne Header oder Message-ID griffe eine spätere Regel, oder der Lauf ließe sich nicht
        // zurücknehmen: Dann bleibt das ganze Postfach liegen.
        let mut lost = Vec::new();
        if with_unsubscribe {
            let wanted = unsubscribe_candidates(rules, account, mailbox, &res.messages, today);
            lost = enrich(
                adapter,
                profile_name,
                profile,
                &pacing,
                on_progress,
                account,
                mailbox,
                true,
                &wanted,
                &mut res.messages,
            )?;
            drop_unknown_headers(&mut res.messages, &wanted);
        }
        let mut found = match_rules(rules, &profile.mail, account, mailbox, &res.messages, today);
        if with_rfc_ids {
            for h in &mut found {
                let wanted: Vec<String> = h
                    .messages
                    .iter()
                    .filter(|m| m.rfc_message_id.is_none())
                    .map(|m| m.local_id.clone())
                    .collect();
                lost.extend(enrich(
                    adapter,
                    profile_name,
                    profile,
                    &pacing,
                    on_progress,
                    account,
                    mailbox,
                    false,
                    &wanted,
                    &mut h.messages,
                )?);
            }
        }
        if let Some(name) = lost.into_iter().next() {
            unreadable.push(name);
            continue;
        }
        scanned.push((account.clone(), mailbox.clone(), res.messages.len()));
        hits.extend(found);
    }

    require_readable(scanned.len(), &unreadable)?;

    let mut reports = Vec::new();
    for h in &mut hits {
        let target = find_mailbox(&h.account, &h.to_mailbox);
        let target_missing = target.is_none();
        if let Some(name) = target {
            h.to_mailbox = name;
        }
        reports.push(RuleReport {
            rule: h.rule.clone(),
            account: h.account.clone(),
            from_mailbox: h.from_mailbox.clone(),
            to_mailbox: h.to_mailbox.clone(),
            matched: h.messages.len(),
            protected: h.protected,
            target_missing,
        });
        if target_missing {
            h.messages.clear();
        }
    }
    hits.retain(|h| !h.messages.is_empty());

    Ok(RulesOutcome {
        scanned,
        unreadable,
        rules: reports,
        hits,
    })
}

/// Liest Regeln aus JSON: ein Array oder `{ "rules": [...] }`, geprüft gegen die bestehenden Regeln.
pub fn parse_new_rules(json: &str, existing: &[MailRule]) -> Result<Vec<MailRule>, MacflyError> {
    let err = |e: serde_json::Error| MacflyError::PlanError(format!("Ungültige Regel-JSON: {e}"));
    let value: serde_json::Value = serde_json::from_str(json).map_err(err)?;
    let list = match value {
        serde_json::Value::Object(mut o) if o.contains_key("rules") => o.remove("rules").unwrap(),
        other => other,
    };
    let new: Vec<MailRule> = serde_json::from_value(list).map_err(err)?;
    if new.is_empty() {
        return Err(MacflyError::PlanError("Keine Regeln angegeben".to_string()));
    }
    let all: Vec<MailRule> = existing.iter().chain(&new).cloned().collect();
    validate_rules(&all)?;
    Ok(new)
}

/// Startregelsätze für `macfly mail rules init`.
pub const TEMPLATES: [&str; 3] = ["notifications", "newsletters", "archive-old"];

/// Liefert die Regeln einer Vorlage für ein Konto; `target` überschreibt den Standard-Zielordner.
pub fn template_rules(
    template: &str,
    account: &str,
    target: Option<&str>,
) -> Result<Vec<MailRule>, MacflyError> {
    let strs = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let (name, default_target) = match template {
        "notifications" => ("notifications", "Benachrichtigungen"),
        "newsletters" => ("newsletters", "Newsletter"),
        "archive-old" => ("archive-old", "Archiv"),
        other => {
            return Err(MacflyError::PlanError(format!(
                "Unbekannte Vorlage '{other}' (erlaubt: {})",
                TEMPLATES.join(", ")
            )));
        }
    };
    let mut rule = MailRule {
        name: name.to_string(),
        account: account.to_string(),
        mailbox: "INBOX".to_string(),
        sender_contains: vec![],
        subject_contains: vec![],
        subject_excludes: vec![],
        older_than_days: None,
        only_read: false,
        list_unsubscribe: None,
        move_to: target.unwrap_or(default_target).to_string(),
    };
    match name {
        "notifications" => {
            rule.sender_contains = strs(&[
                "@github.com",
                "@gitlab.com",
                "@crates.io",
                "@npmjs.com",
                "@cloudflare.com",
            ]);
            rule.subject_excludes = strs(&["run failed", "action required", "security alert"]);
        }
        "newsletters" => {
            rule.list_unsubscribe = Some(true);
            rule.only_read = true;
            rule.older_than_days = Some(7);
        }
        _ => {
            rule.older_than_days = Some(90);
            rule.only_read = true;
        }
    }
    validate_rules(std::slice::from_ref(&rule))?;
    Ok(vec![rule])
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
    #[test]
    fn mailbox_names_ignore_unicode_form_and_case() {
        assert!(macfly_core::names::same_name(
            "Vertra\u{308}ge",
            "Vertr\u{e4}ge"
        ));
        assert!(macfly_core::names::same_name("INBOX", "inbox"));
        assert!(!macfly_core::names::same_name("Vertraege", "Vertr\u{e4}ge"));
    }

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
            list_unsubscribe: None,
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
            has_unsubscribe: None,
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
        let hits = match_rules(
            &rules,
            &MailScopeConfig::default(),
            "iCloud",
            "INBOX",
            &msgs,
            today,
        );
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
        let hits = match_rules(
            &[r],
            &MailScopeConfig::default(),
            "iCloud",
            "INBOX",
            &msgs,
            today,
        );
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
        let hits = match_rules(
            &[r],
            &MailScopeConfig::default(),
            "iCloud",
            "INBOX",
            &[failed, ok],
            today,
        );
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
        assert!(
            match_rules(
                std::slice::from_ref(&r),
                &MailScopeConfig::default(),
                "Google",
                "INBOX",
                &msgs,
                today
            )
            .is_empty()
        );
        assert!(
            match_rules(
                &[r],
                &MailScopeConfig::default(),
                "iCloud",
                "Junk",
                &msgs,
                today
            )
            .is_empty()
        );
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
    fn list_unsubscribe_criterion_matches_only_known_headers() {
        let mut r = rule("news", &[]);
        r.list_unsubscribe = Some(true);
        assert!(validate_rules(std::slice::from_ref(&r)).is_ok());
        let today = days_from_civil(2026, 12, 2);
        let mut yes = msg("1", "a@x.de", "2026-12-01T10:00:00Z", false, false);
        yes.has_unsubscribe = Some(true);
        let mut no = msg("2", "a@x.de", "2026-12-01T10:00:00Z", false, false);
        no.has_unsubscribe = Some(false);
        let unknown = msg("3", "a@x.de", "2026-12-01T10:00:00Z", false, false);
        let scope = MailScopeConfig::default();
        let msgs = [yes, no, unknown];
        let hits = match_rules(
            std::slice::from_ref(&r),
            &scope,
            "iCloud",
            "INBOX",
            &msgs,
            today,
        );
        let ids: Vec<_> = hits[0]
            .messages
            .iter()
            .map(|m| m.local_id.as_str())
            .collect();
        assert_eq!(ids, ["1"]);
        r.list_unsubscribe = Some(false);
        let hits = match_rules(&[r], &scope, "iCloud", "INBOX", &msgs, today);
        let ids: Vec<_> = hits[0]
            .messages
            .iter()
            .map(|m| m.local_id.as_str())
            .collect();
        assert_eq!(ids, ["2"]);
    }

    #[test]
    fn protected_senders_and_subjects_are_never_moved_but_counted() {
        let rules = vec![rule("gh", &["github.com"])];
        let scope = MailScopeConfig {
            protect_senders: vec!["Security@GitHub.com".to_string()],
            protect_subjects: vec!["invoice".to_string()],
            ..MailScopeConfig::default()
        };
        let today = days_from_civil(2026, 12, 2);
        let d = "2026-12-01T10:00:00Z";
        let a = msg("1", "security@github.com", d, false, false);
        let mut b = msg("2", "x@github.com", d, false, false);
        b.subject = "Your Invoice 42".to_string();
        let c = msg("3", "x@github.com", d, false, false);
        let hits = match_rules(&rules, &scope, "iCloud", "INBOX", &[a, b, c], today);
        assert_eq!(hits[0].messages.len(), 1);
        assert_eq!(hits[0].messages[0].local_id, "3");
        assert_eq!(hits[0].protected, 2);
    }

    #[test]
    fn protection_blocks_a_later_rule_too() {
        // Geschützte Mail trifft Regel 1 → zählt dort, darf nicht in Regel 2 landen.
        let rules = vec![rule("a", &["github.com"]), rule("b", &["github"])];
        let scope = MailScopeConfig {
            protect_senders: vec!["notifications@".to_string()],
            ..MailScopeConfig::default()
        };
        let today = days_from_civil(2026, 12, 2);
        let m = msg(
            "1",
            "notifications@github.com",
            "2026-12-01T10:00:00Z",
            false,
            false,
        );
        let hits = match_rules(&rules, &scope, "iCloud", "INBOX", &[m], today);
        assert!(hits.iter().all(|h| h.messages.is_empty()));
        assert_eq!(hits[0].protected, 1);
    }

    #[test]
    fn new_rules_parse_from_array_or_wrapper_and_check_duplicates() {
        let json = serde_json::to_string(&vec![rule("a", &["x"])]).unwrap();
        assert_eq!(parse_new_rules(&json, &[]).unwrap().len(), 1);
        let wrapped = format!("{{\"rules\": {json}}}");
        assert_eq!(parse_new_rules(&wrapped, &[]).unwrap().len(), 1);
        assert!(parse_new_rules(&json, &[rule("A", &["y"])]).is_err());
        assert!(parse_new_rules("[]", &[]).is_err());
        assert!(parse_new_rules(r#"[{"name":"x","account":"a","move_to":"b"}]"#, &[]).is_err());
        assert!(parse_new_rules(r#"[{"bogus":1}]"#, &[]).is_err());
    }

    #[test]
    fn templates_are_valid_and_respect_account_and_target() {
        for t in TEMPLATES {
            let rules = template_rules(t, "iCloud", Some("Ablage")).unwrap();
            assert_eq!(rules.len(), 1);
            assert_eq!(rules[0].account, "iCloud");
            assert_eq!(rules[0].move_to, "Ablage");
            assert!(validate_rules(&rules).is_ok());
        }
        let news = template_rules("newsletters", "iCloud", None).unwrap();
        assert_eq!(news[0].list_unsubscribe, Some(true));
        assert_eq!(news[0].move_to, "Newsletter");
        assert!(template_rules("nope", "iCloud", None).is_err());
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
            protected: 0,
        }];
        match &to_operations(&hits)[0] {
            PlanOperation::MailMoveBatch { messages, .. } => {
                assert_eq!(messages[0].subject, "Betreff 1");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn unsubscribe_candidates_ignore_the_header_check_but_not_other_criteria() {
        let mut news = rule("news", &[]);
        news.list_unsubscribe = Some(true);
        news.older_than_days = Some(7);
        let today = days_from_civil(2026, 12, 2);
        let old = msg("1", "a@x.de", "2026-11-01T10:00:00Z", true, false);
        let fresh = msg("2", "a@x.de", "2026-12-01T10:00:00Z", true, false);
        let flagged = msg("3", "a@x.de", "2026-11-01T10:00:00Z", true, true);
        let ids = unsubscribe_candidates(&[news], "iCloud", "INBOX", &[old, fresh, flagged], today);
        assert_eq!(ids, vec!["1".to_string()]);
    }

    #[test]
    fn a_mail_with_an_unreadable_header_stays() {
        let mail = |id: &str, header: Option<bool>| {
            let mut m = msg(id, "a@x.de", "2026-11-01T10:00:00Z", true, false);
            m.has_unsubscribe = header;
            m
        };
        let mut messages = vec![mail("1", None), mail("2", Some(false)), mail("3", None)];
        drop_unknown_headers(&mut messages, &["1".to_string(), "2".to_string()]);
        let left: Vec<_> = messages.iter().map(|m| m.local_id.as_str()).collect();
        assert_eq!(left, ["2", "3"]);
    }
}
