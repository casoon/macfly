//! Felder der Kalender- und Erinnerungs-Operationen: Hinweise, Wiederholung, Fälligkeit.
//!
//! Prüfung und Klartext für die Vorschau liegen hier, damit Plan, Freigabe-Ansicht und
//! `plan schema` dieselben Regeln zeigen. Zeiten sind immer lokal und ohne Zeitzone.

use serde::{Deserialize, Serialize};

use crate::error::MacflyError;
use crate::plan_text::Lang;

fn is_false(b: &bool) -> bool {
    !*b
}

fn plan_error(msg: impl Into<String>) -> MacflyError {
    MacflyError::PlanError(msg.into())
}

/// Hinweis vor einem Termin: relativ zum Beginn oder zu einem festen Zeitpunkt.
///
/// Kein Ton: Calendar nimmt `sound alarm` ohne Fehler an, legt aber einen gewöhnlichen Hinweis an.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventAlert {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes_before: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
}

/// Neuer Termin (`calendar_create_event`). Keine Teilnehmer, es werden keine Einladungen verschickt.
// Die neuen Felder werden nur geschrieben, wenn sie gesetzt sind: So bleibt der Hash älterer Pläne gültig.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewEvent {
    #[serde(default)]
    pub calendar: Option<String>,
    pub title: String,
    /// `2026-12-03T14:00`, bei `all_day` ein Datum `2026-12-03`.
    pub start: String,
    /// Pflicht, außer bei `all_day` (dann letzter Tag, Standard: der Starttag).
    #[serde(default)]
    pub end: Option<String>,
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub all_day: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alerts: Vec<EventAlert>,
    /// iCalendar-RRULE, z. B. `FREQ=WEEKLY;BYDAY=MO;COUNT=10`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recurrence: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// Änderung an einem Termin (`calendar_update_event`); `title` ist die Gegenprobe zur `uid`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventChange {
    pub calendar: String,
    pub uid: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_title: Option<String>,
    /// Ohne `end` bleibt die Dauer erhalten.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Kommen zu den vorhandenen dazu; entfernen lässt Calendar sie per Skript nicht.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alerts: Vec<EventAlert>,
    /// Pflicht bei Serien: Die Änderung gilt für alle Vorkommen.
    #[serde(default, skip_serializing_if = "is_false")]
    pub whole_series: bool,
}

/// Löscht einen Termin (`calendar_delete_event`); Kalender hat keinen Papierkorb.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventRemoval {
    pub calendar: String,
    pub uid: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub whole_series: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReminderPriority {
    Low,
    Medium,
    High,
}

impl ReminderPriority {
    /// Wert für die Eigenschaft `priority` in Erinnerungen.
    pub fn value(self) -> u8 {
        match self {
            Self::High => 1,
            Self::Medium => 5,
            Self::Low => 9,
        }
    }

    fn label(self, lang: Lang) -> String {
        match self {
            Self::Low => lang.t("niedrig", "low"),
            Self::Medium => lang.t("mittel", "medium"),
            Self::High => lang.t("hoch", "high"),
        }
    }
}

/// Neue Erinnerung (`reminders_create`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewReminder {
    #[serde(default)]
    pub list: Option<String>,
    pub title: String,
    #[serde(default)]
    pub notes: Option<String>,
    /// Fällig: `2026-12-24T09:00` oder ganztägig `2026-12-24`.
    /// Ohne `remind_at` zugleich die Benachrichtigung.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<String>,
    /// Eigener Zeitpunkt der Benachrichtigung (`2026-12-23T09:00`), nur zusammen mit `due`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remind_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<ReminderPriority>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub flagged: bool,
}

/// Prüft `YYYY-MM-DDTHH:MM[:SS]` (lokale Zeit, ohne Zeitzone) samt gültigem Datum und Uhrzeit.
pub fn is_local_iso(s: &str) -> bool {
    let Some((date, time)) = s.split_once('T') else {
        return false;
    };
    let parts: Vec<&str> = time.split(':').collect();
    (2..=3).contains(&parts.len())
        && is_local_date(date)
        && parts
            .iter()
            .zip([24, 60, 60])
            .all(|(p, max)| p.len() == 2 && number(p).is_some_and(|n| n < max))
}

/// Prüft `YYYY-MM-DD` samt Tageszahl des Monats: Ein 30. Februar würde sonst still zum 2. März.
pub fn is_local_date(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    let [y, m, d] = parts[..] else { return false };
    if (y.len(), m.len(), d.len()) != (4, 2, 2) {
        return false;
    }
    let (Some(y), Some(m), Some(d)) = (number(y), number(m), number(d)) else {
        return false;
    };
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = match m {
        2 => 28 + u32::from(leap),
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return false,
    };
    (1..=days).contains(&d)
}

/// Nur Ziffern, ohne das Vorzeichen, das `parse` erlauben würde.
fn number(s: &str) -> Option<u32> {
    if s.bytes().all(|b| b.is_ascii_digit()) {
        s.parse().ok()
    } else {
        None
    }
}

impl EventAlert {
    fn validate(&self) -> Result<(), MacflyError> {
        match (self.minutes_before, self.at.as_deref()) {
            (Some(_), None) => {}
            (None, Some(at)) if is_local_iso(at) => {}
            (None, Some(_)) => {
                return Err(plan_error("Hinweis: `at` muss `YYYY-MM-DDTHH:MM` sein"));
            }
            _ => {
                return Err(plan_error(
                    "Hinweis: genau eines von `minutes_before` und `at` angeben",
                ));
            }
        }
        Ok(())
    }

    /// Klartext, z. B. „2 Wochen vorher“. Bei Ganztägigem zählt Kalender ab 00:00 Uhr.
    pub fn describe(&self, all_day: bool, lang: Lang) -> String {
        let mut text = match (self.minutes_before, &self.at) {
            (Some(0), _) => lang.t("zum Beginn", "at the start"),
            (Some(m), _) => {
                let (n, de, en) = [
                    (10_080, ("Woche", "Wochen"), ("week", "weeks")),
                    (1_440, ("Tag", "Tage"), ("day", "days")),
                    (60, ("Stunde", "Stunden"), ("hour", "hours")),
                    (1, ("Minute", "Minuten"), ("minute", "minutes")),
                ]
                .into_iter()
                .find(|(unit, _, _)| m % unit == 0)
                .map(|(unit, de, en)| (m / unit, de, en))
                .unwrap_or((m, ("Minute", "Minuten"), ("minute", "minutes")));
                let pick = |w: (&'static str, &'static str)| if n == 1 { w.0 } else { w.1 };
                match lang {
                    Lang::De => format!("{n} {} vorher", pick(de)),
                    Lang::En => format!("{n} {} before", pick(en)),
                }
            }
            (None, Some(at)) => at.clone(),
            (None, None) => String::new(),
        };
        if all_day && self.minutes_before.is_some() {
            text.push_str(&lang.t(" (ab 00:00 Uhr gerechnet)", " (counted from 00:00)"));
        }
        text
    }
}

fn describe_alerts(alerts: &[EventAlert], all_day: bool, lang: Lang) -> String {
    alerts
        .iter()
        .map(|a| a.describe(all_day, lang))
        .collect::<Vec<_>>()
        .join("; ")
}

fn check_url(url: &Option<String>) -> Result<(), MacflyError> {
    let Some(u) = url else { return Ok(()) };
    let has_scheme = u.split_once(':').is_some_and(|(scheme, rest)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
            && !rest.is_empty()
    });
    if !has_scheme || u.chars().any(char::is_whitespace) {
        return Err(plan_error(
            "Termin: `url` muss eine vollständige Adresse sein, z. B. `https://example.org`",
        ));
    }
    Ok(())
}

impl NewEvent {
    pub fn validate(&self) -> Result<(), MacflyError> {
        if self.title.trim().is_empty() {
            return Err(plan_error("calendar.create_event benötigt einen Titel"));
        }
        let valid = match (&self.end, self.all_day) {
            (None, true) => is_local_date(&self.start),
            (Some(end), true) => {
                is_local_date(&self.start) && is_local_date(end) && *end >= self.start
            }
            (Some(end), false) => {
                is_local_iso(&self.start) && is_local_iso(end) && *end > self.start
            }
            (None, false) => false,
        };
        if !valid {
            return Err(plan_error(if self.all_day {
                "calendar.create_event: bei `all_day` `start` und optional `end` (letzter Tag) als `YYYY-MM-DD`"
            } else {
                "calendar.create_event: `start`/`end` als `YYYY-MM-DDTHH:MM`, Ende nach Start"
            }));
        }
        for a in &self.alerts {
            a.validate()?;
        }
        if let Some(rule) = &self.recurrence {
            Recurrence::parse(rule)?;
        }
        check_url(&self.url)
    }

    pub fn time_text(&self) -> String {
        match &self.end {
            Some(end) if *end != self.start => format!("{} – {end}", self.start),
            _ => self.start.clone(),
        }
    }

    /// Kurzform der Zusatzangaben für die einzeilige Vorschau.
    pub fn extras(&self, lang: Lang) -> String {
        let mut out = String::new();
        if self.all_day {
            out.push_str(&format!(" · {}", lang.t("ganztägig", "all day")));
        }
        if let Some(rule) = self.recurrence_text(lang) {
            out.push_str(&format!(" · {rule}"));
        }
        if !self.alerts.is_empty() {
            out.push_str(&format!(
                " · {}: {}",
                lang.t("Hinweise", "Alerts"),
                describe_alerts(&self.alerts, self.all_day, lang)
            ));
        }
        out
    }

    fn recurrence_text(&self, lang: Lang) -> Option<String> {
        let rule = self.recurrence.as_deref()?;
        Some(Recurrence::parse(rule).map_or_else(|_| rule.to_string(), |r| r.describe(lang)))
    }

    pub fn lines(&self, lang: Lang) -> Vec<String> {
        let mut out = vec![if self.all_day {
            format!("{} ({})", self.time_text(), lang.t("ganztägig", "all day"))
        } else {
            self.time_text()
        }];
        let mut add = |label: String, value: Option<String>| {
            if let Some(v) = value {
                out.push(format!("{label}: {v}"));
            }
        };
        add(
            lang.t("Kalender", "Calendar"),
            Some(self.calendar.clone().unwrap_or_else(|| {
                lang.t(
                    "nicht angegeben, der erste beschreibbare",
                    "not given, the first writable one",
                )
            })),
        );
        add(
            lang.t("Wiederholung", "Repeats"),
            self.recurrence_text(lang),
        );
        for a in &self.alerts {
            add(
                lang.t("Hinweis", "Alert"),
                Some(a.describe(self.all_day, lang)),
            );
        }
        add(lang.t("Ort", "Location"), self.location.clone());
        add("URL".to_string(), self.url.clone());
        add(lang.t("Notiz", "Notes"), self.notes.clone());
        out
    }
}

fn require_event_ref(calendar: &str, uid: &str, title: &str) -> Result<(), MacflyError> {
    if [calendar, uid, title].iter().any(|s| s.trim().is_empty()) {
        return Err(plan_error(
            "Termin-Operation benötigt `calendar`, `uid` und `title` aus `calendar events`",
        ));
    }
    Ok(())
}

fn series_line(whole_series: bool, lang: Lang) -> Option<String> {
    whole_series.then(|| {
        lang.t(
            "Gilt für die ganze Serie, alle Vorkommen.",
            "Applies to the whole series, every occurrence.",
        )
    })
}

impl EventChange {
    pub fn validate(&self) -> Result<(), MacflyError> {
        require_event_ref(&self.calendar, &self.uid, &self.title)?;
        let times: Vec<&String> = self.start.iter().chain(&self.end).collect();
        let changes = !times.is_empty()
            || self.new_title.is_some()
            || self.location.is_some()
            || self.notes.is_some()
            || self.url.is_some()
            || !self.alerts.is_empty();
        if !changes {
            return Err(plan_error(
                "calendar.update_event: keine Änderung angegeben",
            ));
        }
        if self.new_title.as_ref().is_some_and(|t| t.trim().is_empty()) {
            return Err(plan_error("calendar.update_event: `new_title` ist leer"));
        }
        let timed = times.iter().all(|t| is_local_iso(t));
        let dated = times.iter().all(|t| is_local_date(t));
        let ordered = match (&self.start, &self.end) {
            (Some(s), Some(e)) => e > s || (dated && e == s),
            _ => true,
        };
        if !(timed || dated) || !ordered {
            return Err(plan_error(
                "calendar.update_event: `start`/`end` als `YYYY-MM-DDTHH:MM` (Ganztägiges: `YYYY-MM-DD`), Ende nach Start",
            ));
        }
        for a in &self.alerts {
            a.validate()?;
        }
        check_url(&self.url)
    }

    pub fn lines(&self, lang: Lang) -> Vec<String> {
        let mut out = vec![format!(
            "{}: {}",
            lang.t("Kalender", "Calendar"),
            self.calendar
        )];
        let fields = [
            (lang.t("Neuer Titel", "New title"), self.new_title.clone()),
            (lang.t("Neuer Beginn", "New start"), self.start.clone()),
            (lang.t("Neues Ende", "New end"), self.end.clone()),
            (lang.t("Neuer Ort", "New location"), self.location.clone()),
            (lang.t("Neue URL", "New URL"), self.url.clone()),
            (lang.t("Neue Notiz", "New notes"), self.notes.clone()),
        ];
        out.extend(
            fields
                .into_iter()
                .filter_map(|(label, value)| Some(format!("{label}: {}", value?))),
        );
        if self.start.is_some() && self.end.is_none() {
            out.push(lang.t("Die Dauer bleibt gleich.", "The duration stays the same."));
        }
        out.extend(self.alerts.iter().map(|a| {
            format!(
                "{}: {}",
                lang.t("Neuer Hinweis", "New alert"),
                a.describe(false, lang)
            )
        }));
        out.extend(series_line(self.whole_series, lang));
        out
    }
}

impl EventRemoval {
    pub fn validate(&self) -> Result<(), MacflyError> {
        require_event_ref(&self.calendar, &self.uid, &self.title)
    }

    pub fn lines(&self, lang: Lang) -> Vec<String> {
        let mut out = vec![format!(
            "{}: {}",
            lang.t("Kalender", "Calendar"),
            self.calendar
        )];
        out.extend(series_line(self.whole_series, lang));
        out.push(lang.t(
            "Endgültig: Kalender hat keinen Papierkorb.",
            "Final: Calendar has no Trash.",
        ));
        out
    }
}

impl NewReminder {
    pub fn validate(&self) -> Result<(), MacflyError> {
        if self.title.trim().is_empty() {
            return Err(plan_error(
                "reminders.create benötigt einen nicht-leeren Titel",
            ));
        }
        if let Some(due) = &self.due
            && !is_local_iso(due)
            && !is_local_date(due)
        {
            return Err(plan_error(
                "reminders.create: `due` muss `YYYY-MM-DDTHH:MM` oder `YYYY-MM-DD` (ganztägig) sein",
            ));
        }
        if let Some(at) = &self.remind_at {
            if !is_local_iso(at) {
                return Err(plan_error(
                    "reminders.create: `remind_at` muss `YYYY-MM-DDTHH:MM` sein",
                ));
            }
            if self.due.is_none() {
                return Err(plan_error(
                    "reminders.create: `remind_at` braucht `due`; für nur einen Zeitpunkt reicht `due`",
                ));
            }
        }
        Ok(())
    }

    /// Kurzform von Fälligkeit, Benachrichtigung, Priorität und Markierung.
    pub fn extras(&self, lang: Lang) -> String {
        let mut out = String::new();
        match (&self.due, &self.remind_at) {
            (Some(due), Some(at)) => out.push_str(&format!(
                " · {} {due} · {} {at}",
                lang.t("fällig", "due"),
                lang.t("Hinweis", "notification")
            )),
            (Some(due), None) => out.push_str(&format!(
                " · {} {due}",
                lang.t("fällig mit Hinweis", "due with notification")
            )),
            (None, _) => {}
        }
        if let Some(p) = self.priority {
            out.push_str(&format!(
                " · {} {}",
                lang.t("Priorität", "priority"),
                p.label(lang)
            ));
        }
        if self.flagged {
            out.push_str(&format!(" · {}", lang.t("markiert", "flagged")));
        }
        out
    }
}

fn english_ordinal(n: i32) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

const DAYS: [(&str, &str, &str); 7] = [
    ("MO", "Mo", "Mon"),
    ("TU", "Di", "Tue"),
    ("WE", "Mi", "Wed"),
    ("TH", "Do", "Thu"),
    ("FR", "Fr", "Fri"),
    ("SA", "Sa", "Sat"),
    ("SU", "So", "Sun"),
];

const MONTHS: [(&str, &str); 12] = [
    ("Januar", "January"),
    ("Februar", "February"),
    ("März", "March"),
    ("April", "April"),
    ("Mai", "May"),
    ("Juni", "June"),
    ("Juli", "July"),
    ("August", "August"),
    ("September", "September"),
    ("Oktober", "October"),
    ("November", "November"),
    ("Dezember", "December"),
];

/// Geprüfte iCalendar-Wiederholung. Erlaubt sind nur Teile, die die Vorschau in Worten zeigen kann.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recurrence {
    freq: Freq,
    interval: u32,
    count: Option<u32>,
    until: Option<String>,
    /// Nummer (0 = jeder, -1 = letzter) und Index in `DAYS`.
    by_day: Vec<(i32, usize)>,
    by_month_day: Vec<i32>,
    by_month: Vec<i32>,
    by_set_pos: Vec<i32>,
    rule: String,
}

impl Recurrence {
    pub fn parse(raw: &str) -> Result<Self, MacflyError> {
        let bad = |why: &str| plan_error(format!("Wiederholung '{raw}': {why}"));
        let rule = raw.trim().to_ascii_uppercase();
        let rule = rule.strip_prefix("RRULE:").unwrap_or(&rule);
        let rule = rule.trim_end_matches(';').to_string();
        let mut freq = None;
        let mut r = Self {
            freq: Freq::Daily,
            interval: 1,
            count: None,
            until: None,
            by_day: Vec::new(),
            by_month_day: Vec::new(),
            by_month: Vec::new(),
            by_set_pos: Vec::new(),
            rule: rule.clone(),
        };
        let positive = |v: &str| v.parse::<u32>().ok().filter(|n| *n > 0);
        let list = |v: &str, min: i32, max: i32| -> Option<Vec<i32>> {
            v.split(',')
                .map(|x| {
                    let n = x.parse::<i32>().ok()?;
                    (n != 0 && (min..=max).contains(&n)).then_some(n)
                })
                .collect()
        };
        for part in rule.split(';') {
            let (key, v) = part
                .split_once('=')
                .ok_or_else(|| bad("erwartet `SCHLÜSSEL=WERT`, durch `;` getrennt"))?;
            let ok = match key {
                "FREQ" => {
                    freq = match v {
                        "DAILY" => Some(Freq::Daily),
                        "WEEKLY" => Some(Freq::Weekly),
                        "MONTHLY" => Some(Freq::Monthly),
                        "YEARLY" => Some(Freq::Yearly),
                        _ => None,
                    };
                    freq.is_some()
                }
                "INTERVAL" => positive(v).map(|n| r.interval = n).is_some(),
                "COUNT" => positive(v).map(|n| r.count = Some(n)).is_some(),
                "UNTIL" => {
                    let b = v.trim_end_matches('Z').as_bytes();
                    r.until = Some(v.to_string());
                    (v.len() == 8 || b.len() == 15)
                        && b.iter().enumerate().all(|(i, c)| {
                            if i == 8 {
                                *c == b'T'
                            } else {
                                c.is_ascii_digit()
                            }
                        })
                }
                "BYDAY" => v
                    .split(',')
                    .map(|x| {
                        let (n, day) = x.split_at_checked(x.len().checked_sub(2)?)?;
                        let idx = DAYS.iter().position(|(k, _, _)| *k == day)?;
                        let n = if n.is_empty() {
                            0
                        } else {
                            n.parse::<i32>().ok().filter(|n| *n != 0 && n.abs() <= 53)?
                        };
                        Some((n, idx))
                    })
                    .collect::<Option<Vec<_>>>()
                    .map(|d| r.by_day = d)
                    .is_some(),
                "BYMONTHDAY" => list(v, -31, 31).map(|l| r.by_month_day = l).is_some(),
                "BYMONTH" => list(v, 1, 12).map(|l| r.by_month = l).is_some(),
                "BYSETPOS" => list(v, -366, 366).map(|l| r.by_set_pos = l).is_some(),
                "WKST" => DAYS.iter().any(|(k, _, _)| *k == v),
                _ => {
                    return Err(bad(&format!("`{key}` wird nicht unterstützt")));
                }
            };
            if !ok {
                return Err(bad(&format!("ungültiger Wert für `{key}`")));
            }
        }
        r.freq = freq.ok_or_else(|| bad("`FREQ` fehlt"))?;
        if r.count.is_some() && r.until.is_some() {
            return Err(bad("`COUNT` und `UNTIL` schließen sich aus"));
        }
        if matches!(r.freq, Freq::Daily | Freq::Weekly) && r.by_day.iter().any(|(n, _)| *n != 0) {
            return Err(bad(
                "nummerierte Wochentage gehen nur mit `MONTHLY` oder `YEARLY`",
            ));
        }
        Ok(r)
    }

    /// Normalisierte Regel ohne `RRULE:`, wie Kalender sie erwartet.
    pub fn rule(&self) -> &str {
        &self.rule
    }

    /// Klartext, z. B. „alle 2 Wochen am Mo, Mi, 10 Mal“.
    pub fn describe(&self, lang: Lang) -> String {
        let n = self.interval;
        let (every, plural) = match self.freq {
            Freq::Daily => (lang.t("täglich", "every day"), lang.t("Tage", "days")),
            Freq::Weekly => (
                lang.t("wöchentlich", "every week"),
                lang.t("Wochen", "weeks"),
            ),
            Freq::Monthly => (
                lang.t("monatlich", "every month"),
                lang.t("Monate", "months"),
            ),
            Freq::Yearly => (lang.t("jährlich", "every year"), lang.t("Jahre", "years")),
        };
        let mut out = if n == 1 {
            every
        } else {
            format!("{} {n} {plural}", lang.t("alle", "every"))
        };
        let nth = |n: i32| match (n, lang) {
            (-1, Lang::De) => "letzten".to_string(),
            (-1, Lang::En) => "last".to_string(),
            (n, Lang::De) if n < 0 => format!("{}.-letzten", -n),
            (n, Lang::En) if n < 0 => format!("{} from last", english_ordinal(-n)),
            (n, Lang::De) => format!("{n}."),
            (n, Lang::En) => english_ordinal(n),
        };
        let on = lang.t("am", "on");
        if !self.by_day.is_empty() {
            let days: Vec<String> = self
                .by_day
                .iter()
                .map(|(n, d)| {
                    let name = lang.t(DAYS[*d].1, DAYS[*d].2);
                    if *n == 0 {
                        name
                    } else {
                        format!("{} {name}", nth(*n))
                    }
                })
                .collect();
            out.push_str(&format!(" {on} {}", days.join(", ")));
        }
        if !self.by_month_day.is_empty() {
            let days: Vec<String> = self.by_month_day.iter().map(|n| nth(*n)).collect();
            out.push_str(&format!(
                " {on} {} {}",
                days.join(", "),
                lang.t("Tag des Monats", "day of the month")
            ));
        }
        if !self.by_month.is_empty() {
            let months: Vec<String> = self
                .by_month
                .iter()
                .map(|m| {
                    let (de, en) = MONTHS[*m as usize - 1];
                    lang.t(de, en)
                })
                .collect();
            out.push_str(&format!(" {} {}", lang.t("im", "in"), months.join(", ")));
        }
        if !self.by_set_pos.is_empty() {
            let pos: Vec<String> = self.by_set_pos.iter().map(|n| nth(*n)).collect();
            out.push_str(&format!(
                ", {} {} {}",
                lang.t("davon nur den", "only the"),
                pos.join(", "),
                lang.t("Treffer", "match")
            ));
        }
        out.push_str(", ");
        out.push_str(&match (self.count, &self.until) {
            (Some(1), _) => lang.t("1 Mal", "once"),
            (Some(c), _) => format!("{c} {}", lang.t("Mal", "times")),
            (None, Some(u)) => format!(
                "{} {}-{}-{}",
                lang.t("bis", "until"),
                &u[..4],
                &u[4..6],
                &u[6..8]
            ),
            (None, None) => lang.t("ohne Ende", "no end"),
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn before(minutes: u32) -> EventAlert {
        EventAlert {
            minutes_before: Some(minutes),
            ..Default::default()
        }
    }

    fn event() -> NewEvent {
        NewEvent {
            title: "Abgabe".to_string(),
            start: "2027-03-01".to_string(),
            all_day: true,
            ..Default::default()
        }
    }

    #[test]
    fn all_day_events_use_plain_dates() {
        assert!(event().validate().is_ok());
        let end = |e: &str| NewEvent {
            end: Some(e.to_string()),
            ..event()
        };
        assert!(end("2027-03-02").validate().is_ok());
        assert!(end("2027-02-28").validate().is_err());
        assert!(end("2027-03-02T10:00").validate().is_err());
        let timed = NewEvent {
            all_day: false,
            ..event()
        };
        assert!(timed.validate().is_err());
    }

    #[test]
    fn alerts_need_exactly_one_time_and_no_sound() {
        assert!(before(10).validate().is_ok());
        assert!(EventAlert::default().validate().is_err());
        let both = EventAlert {
            at: Some("2027-02-15T09:00".to_string()),
            ..before(10)
        };
        assert!(both.validate().is_err());
        let sound = r#"{"minutes_before":10,"sound":"Glass"}"#;
        assert!(serde_json::from_str::<EventAlert>(sound).is_err());
    }

    #[test]
    fn preview_shows_every_alert() {
        let e = NewEvent {
            alerts: vec![before(20_160), before(1_440)],
            all_day: false,
            start: "2027-03-01T09:00".to_string(),
            end: Some("2027-03-01T10:00".to_string()),
            ..event()
        };
        let de = e.lines(Lang::De).join("\n");
        assert!(de.contains("Hinweis: 2 Wochen vorher"));
        assert!(de.contains("Hinweis: 1 Tag vorher"));
        assert_eq!(
            e.extras(Lang::En),
            " · Alerts: 2 weeks before; 1 day before"
        );
        assert_eq!(before(90).describe(false, Lang::En), "90 minutes before");
        assert_eq!(before(0).describe(false, Lang::De), "zum Beginn");
    }

    #[test]
    fn recurrence_reads_as_plain_words() {
        let de = |r: &str| Recurrence::parse(r).unwrap().describe(Lang::De);
        let en = |r: &str| Recurrence::parse(r).unwrap().describe(Lang::En);
        assert_eq!(
            de("RRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE;COUNT=10"),
            "alle 2 Wochen am Mo, Mi, 10 Mal"
        );
        assert_eq!(
            en("FREQ=MONTHLY;BYDAY=-1FR;UNTIL=20271231T225959Z"),
            "every month on last Fri, until 2027-12-31"
        );
        assert_eq!(
            en("FREQ=YEARLY;BYMONTH=5;BYDAY=2SU"),
            "every year on 2nd Sun in May, no end"
        );
        assert_eq!(de("freq=yearly"), "jährlich, ohne Ende");
    }

    #[test]
    fn recurrence_rejects_what_the_preview_cannot_explain() {
        for rule in [
            "",
            "INTERVAL=2",
            "FREQ=HOURLY",
            "FREQ=DAILY;INTERVAL=0",
            "FREQ=DAILY;BYHOUR=9",
            "FREQ=DAILY;COUNT=2;UNTIL=20270101",
            "FREQ=DAILY;UNTIL=2027",
            "FREQ=WEEKLY;BYDAY=2MO",
            "FREQ=WEEKLY;BYDAY=Ü",
        ] {
            assert!(Recurrence::parse(rule).is_err(), "{rule}");
        }
    }

    #[test]
    fn updates_need_a_reference_and_a_change() {
        let base = EventChange {
            calendar: "Arbeit".to_string(),
            uid: "U".to_string(),
            title: "T".to_string(),
            ..Default::default()
        };
        assert!(base.validate().is_err());
        let alert = EventChange {
            alerts: vec![before(10)],
            ..base.clone()
        };
        assert!(alert.validate().is_ok());
        assert!(
            EventChange {
                title: String::new(),
                ..alert
            }
            .validate()
            .is_err()
        );
        let mixed = EventChange {
            start: Some("2027-03-01".to_string()),
            end: Some("2027-03-01T10:00".to_string()),
            ..base
        };
        assert!(mixed.validate().is_err());
    }

    #[test]
    fn reminders_check_the_due_date() {
        let r = |due: &str| NewReminder {
            title: "x".to_string(),
            due: Some(due.to_string()),
            ..Default::default()
        };
        assert!(r("2026-12-24").validate().is_ok());
        assert!(r("2026-12-24T09:00").validate().is_ok());
        assert!(r("morgen").validate().is_err());
    }

    #[test]
    fn reminders_take_a_separate_notification_time() {
        let r = |due: Option<&str>, at: &str| NewReminder {
            title: "x".to_string(),
            due: due.map(str::to_string),
            remind_at: Some(at.to_string()),
            ..Default::default()
        };
        let ok = r(Some("2026-12-24"), "2026-12-23T09:00");
        assert!(ok.validate().is_ok());
        assert_eq!(
            ok.extras(Lang::En),
            " · due 2026-12-24 · notification 2026-12-23T09:00"
        );
        assert!(r(Some("2026-12-24"), "2026-12-23").validate().is_err());
        assert!(r(None, "2026-12-23T09:00").validate().is_err());
    }
}
