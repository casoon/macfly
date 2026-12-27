use macfly_core::calendar::Recurrence;
use macfly_core::error::MacflyError;
use macfly_core::model::{CalendarEvent, CalendarSummary, ReminderItem};
use macfly_core::plan::{PlanOperation, PlanStore, StoredPlan};
use serde::{Deserialize, Serialize};

use crate::jxa::run_jxa;

const SCRIPT_CALENDAR: &str = concat!(
    include_str!("../scripts/calendar_common.js"),
    include_str!("../scripts/calendar_rrule.js"),
    include_str!("../scripts/calendar_events.js")
);
const SCRIPT_CALENDAR_LOOKUP: &str = concat!(
    include_str!("../scripts/calendar_common.js"),
    include_str!("../scripts/calendar_lookup.js")
);
const SCRIPT_REMINDERS: &str = include_str!("../scripts/reminders_list.js");
const SCRIPT_CALENDAR_MUTATE: &str = concat!(
    include_str!("../scripts/calendar_common.js"),
    include_str!("../scripts/calendar_mutate.js")
);
const SCRIPT_REMINDERS_MUTATE: &str = include_str!("../scripts/reminders_mutate.js");

#[derive(Debug, Deserialize)]
struct RawMutateResponse {
    ok: bool,
    detail: String,
}

pub struct CalendarAdapter {
    timeout_secs: u64,
}

pub struct RemindersAdapter {
    timeout_secs: u64,
}

#[derive(Debug, Serialize)]
pub struct CalendarEventsResult {
    pub schema_version: String,
    pub days: u32,
    pub total_matched: usize,
    pub returned: usize,
    pub events: Vec<CalendarEvent>,
    /// Kalender, die sich nicht lesen ließen.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unreadable_calendars: Vec<String>,
    /// Serien mit einer Regel, deren weitere Vorkommen nicht berechnet werden.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unexpanded_series: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct RemindersListResult {
    pub schema_version: String,
    pub total_matched: usize,
    pub returned: usize,
    pub reminders: Vec<ReminderItem>,
    pub lists: Vec<ListSummary>,
    /// Listen, die Erinnerungen nicht lesen konnte; ihre Einträge fehlen.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unreadable_lists: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListSummary {
    pub name: String,
    pub open_count: usize,
}

#[derive(Debug, Serialize)]
pub struct DuplicateGroup {
    pub list: String,
    pub title: String,
    pub count: usize,
    pub ids: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct RemindersAudit {
    pub schema_version: String,
    pub open: usize,
    pub overdue: Vec<ReminderItem>,
    pub without_due_date: usize,
    pub without_due_date_examples: Vec<ReminderItem>,
    pub duplicates: Vec<DuplicateGroup>,
    pub older_than_days: u64,
    pub old_open: Vec<ReminderItem>,
    pub empty_lists: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct EventPair {
    pub first: CalendarEvent,
    pub second: CalendarEvent,
    /// Überschneidung (negativ) oder Pause (positiv) in Minuten.
    pub gap_minutes: i64,
}

#[derive(Debug, Serialize)]
pub struct CalendarConflicts {
    pub schema_version: String,
    pub days: u32,
    pub overlaps: Vec<EventPair>,
    /// Termine ohne Puffer (weniger als 15 Minuten Pause).
    pub tight: Vec<EventPair>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unreadable_calendars: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unexpanded_series: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct RawCalendarResponse {
    total_matched: usize,
    events: Vec<CalendarEvent>,
    unreadable_calendars: Vec<String>,
    unexpanded_series: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct RawDuplicate {
    calendar: String,
    title: String,
    start: String,
}

#[derive(Debug, Deserialize)]
struct RawRemindersResponse {
    total_matched: usize,
    reminders: Vec<ReminderItem>,
    #[serde(default)]
    lists: Vec<ListSummary>,
    #[serde(default)]
    unreadable_lists: Vec<String>,
}

impl CalendarAdapter {
    pub fn new(timeout_secs: u64) -> Self {
        Self { timeout_secs }
    }

    pub fn events(
        &self,
        days: u32,
        calendar: Option<&str>,
        limit: usize,
    ) -> Result<CalendarEventsResult, MacflyError> {
        let payload = serde_json::json!({
            "days": days,
            "calendar": calendar,
            "limit": limit,
        });
        let raw: RawCalendarResponse = run_jxa(
            "Apple Calendar",
            SCRIPT_CALENDAR,
            &payload,
            self.timeout_secs,
        )?;
        let returned = raw.events.len();
        Ok(CalendarEventsResult {
            schema_version: "1.0".to_string(),
            days,
            total_matched: raw.total_matched,
            returned,
            events: raw.events,
            unreadable_calendars: raw.unreadable_calendars,
            unexpanded_series: raw.unexpanded_series,
        })
    }

    /// Alle Kalender mit Schreibrecht und dem Ziel für Termine ohne Kalenderangabe.
    pub fn list(&self) -> Result<Vec<CalendarSummary>, MacflyError> {
        run_jxa(
            "Apple Calendar",
            SCRIPT_CALENDAR_LOOKUP,
            &serde_json::json!({ "action": "list" }),
            self.timeout_secs,
        )
    }

    /// Ergänzt einen neuen Plan um Warnungen, wenn es geplante Termine (Titel und Beginn) schon gibt.
    /// Lässt sich der Kalender nicht lesen, steht auch das als Warnung im Plan.
    pub fn warn_about_duplicates(
        &self,
        store: &PlanStore,
        mut plan: StoredPlan,
    ) -> Result<StoredPlan, MacflyError> {
        let events: Vec<_> = plan
            .operations
            .iter()
            .filter_map(|op| match op {
                PlanOperation::CalendarCreateEvent(e) => Some(e),
                _ => None,
            })
            .collect();
        if events.is_empty() {
            return Ok(plan);
        }
        let found: Result<Vec<RawDuplicate>, MacflyError> = run_jxa(
            "Apple Calendar",
            SCRIPT_CALENDAR_LOOKUP,
            &serde_json::json!({ "action": "duplicates", "events": events }),
            self.timeout_secs,
        );
        plan.warnings = match found {
            Ok(list) => list
                .into_iter()
                .map(|d| {
                    format!(
                        "Im Kalender '{}' gibt es schon einen Termin '{}' mit Beginn {}",
                        d.calendar, d.title, d.start
                    )
                })
                .collect(),
            Err(e) => vec![format!("Prüfung auf doppelte Termine nicht möglich: {e}")],
        };
        if !plan.warnings.is_empty() {
            store.save(&plan)?;
        }
        Ok(plan)
    }
}

/// Überschneidungen und Paare mit weniger als 15 Minuten Pause; Ganztägiges zählt nicht.
fn find_conflicts(events: Vec<CalendarEvent>) -> (Vec<EventPair>, Vec<EventPair>) {
    let mut timed: Vec<(i64, i64, CalendarEvent)> = events
        .into_iter()
        .filter(|e| !e.all_day)
        .filter_map(|e| {
            let s = crate::mail::iso_epoch(e.start_at.as_deref()?)?;
            let en = crate::mail::iso_epoch(e.end_at.as_deref()?)?;
            Some((s, en, e))
        })
        .collect();
    timed.sort_by_key(|(s, _, _)| *s);
    let (mut overlaps, mut tight) = (Vec::new(), Vec::new());
    for i in 0..timed.len() {
        // Nur mit dem direkt folgenden Termin vergleichen, plus alle, die in den aktuellen hineinragen.
        for j in (i + 1)..timed.len() {
            let gap = (timed[j].0 - timed[i].1) / 60;
            if gap >= 15 {
                break;
            }
            let pair = EventPair {
                first: timed[i].2.clone(),
                second: timed[j].2.clone(),
                gap_minutes: gap,
            };
            if gap < 0 {
                overlaps.push(pair);
            } else {
                tight.push(pair);
            }
        }
    }
    (overlaps, tight)
}

impl CalendarAdapter {
    /// Überschneidungen und Termine ohne Puffer in den nächsten `days` Tagen (nur lesend, Ganztägiges zählt nicht).
    pub fn conflicts(&self, days: u32) -> Result<CalendarConflicts, MacflyError> {
        let res = CalendarAdapter::new(self.timeout_secs.max(240)).events(days, None, 0)?;
        let (overlaps, tight) = find_conflicts(res.events);
        Ok(CalendarConflicts {
            schema_version: "1.0".to_string(),
            days,
            overlaps,
            tight,
            unreadable_calendars: res.unreadable_calendars,
            unexpanded_series: res.unexpanded_series,
        })
    }

    pub fn execute_operation(&self, op: &PlanOperation) -> Result<String, MacflyError> {
        let mut payload = serde_json::to_value(op)?;
        match op {
            PlanOperation::CalendarCreateEvent(e) => {
                if let Some(rule) = &e.recurrence {
                    payload["recurrence"] = Recurrence::parse(rule)?.rule().into();
                }
            }
            PlanOperation::CalendarUpdateEvent(_) | PlanOperation::CalendarDeleteEvent(_) => {}
            _ => {
                return Err(MacflyError::PlanError(
                    "Operation gehört nicht zum Kalender-Adapter".to_string(),
                ));
            }
        }
        let res: RawMutateResponse = run_jxa(
            "Apple Calendar",
            SCRIPT_CALENDAR_MUTATE,
            &payload,
            self.timeout_secs,
        )?;
        if !res.ok {
            return Err(MacflyError::ScriptError(res.detail));
        }
        Ok(res.detail)
    }
}

impl RemindersAdapter {
    pub fn new(timeout_secs: u64) -> Self {
        Self { timeout_secs }
    }

    pub fn list(
        &self,
        list_filter: Option<&str>,
        overdue_only: bool,
        limit: usize,
    ) -> Result<RemindersListResult, MacflyError> {
        let payload = serde_json::json!({
            "list": list_filter,
            "overdue_only": overdue_only,
            "limit": limit,
        });
        let raw: RawRemindersResponse = run_jxa(
            "Apple Reminders",
            SCRIPT_REMINDERS,
            &payload,
            self.timeout_secs,
        )?;
        let returned = raw.reminders.len();
        Ok(RemindersListResult {
            schema_version: "1.0".to_string(),
            total_matched: raw.total_matched,
            returned,
            reminders: raw.reminders,
            lists: raw.lists,
            unreadable_lists: raw.unreadable_lists,
        })
    }

    /// Lesender Überblick über offene Erinnerungen: überfällig, ohne Datum, doppelt, sehr alt, leere Listen.
    pub fn audit(&self, older_than_days: u64) -> Result<RemindersAudit, MacflyError> {
        // Ein Audit liest alle offenen Erinnerungen; das darf auf großen Beständen länger dauern.
        let all = RemindersAdapter::new(self.timeout_secs.max(240)).list(None, false, 0)?;
        let today = crate::mail::today_days();
        let mut by_key: std::collections::BTreeMap<(String, String), Vec<String>> =
            Default::default();
        let mut overdue = Vec::new();
        let mut no_due = Vec::new();
        let mut old_open = Vec::new();
        for r in &all.reminders {
            if r.overdue {
                overdue.push(r.clone());
            }
            if r.due_at.is_none() {
                no_due.push(r.clone());
            }
            if r.created_at
                .as_deref()
                .and_then(|d| crate::mail::age_days(d, today))
                .is_some_and(|a| a >= older_than_days)
            {
                old_open.push(r.clone());
            }
            by_key
                .entry((r.list.clone(), r.title.trim().to_lowercase()))
                .or_default()
                .push(r.id.clone());
        }
        let mut duplicates: Vec<DuplicateGroup> = by_key
            .into_iter()
            .filter(|(_, ids)| ids.len() > 1)
            .map(|((list, title), ids)| DuplicateGroup {
                list,
                title,
                count: ids.len(),
                ids,
            })
            .collect();
        duplicates.sort_by_key(|d| std::cmp::Reverse(d.count));
        old_open.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        old_open.truncate(50);
        Ok(RemindersAudit {
            schema_version: "1.0".to_string(),
            open: all.reminders.len(),
            overdue: overdue.into_iter().take(50).collect(),
            without_due_date: no_due.len(),
            without_due_date_examples: no_due.into_iter().take(30).collect(),
            duplicates,
            older_than_days,
            old_open,
            empty_lists: all
                .lists
                .iter()
                .filter(|l| l.open_count == 0)
                .map(|l| l.name.clone())
                .collect(),
        })
    }

    pub fn execute_operation(&self, op: &PlanOperation) -> Result<String, MacflyError> {
        let payload = match op {
            PlanOperation::RemindersCreate(r) => serde_json::json!({
                "action": "reminders_create",
                "list": r.list,
                "title": r.title,
                "notes": r.notes,
                "due": r.due,
                "remind_at": r.remind_at,
                "priority": r.priority.map(|p| p.value()),
                "flagged": r.flagged,
            }),
            PlanOperation::RemindersComplete {
                reminders,
                completed,
            } => serde_json::json!({
                "action": "reminders_complete",
                "reminders": reminders,
                "completed": completed,
            }),
            PlanOperation::RemindersReschedule { reminders, due } => serde_json::json!({
                "action": "reminders_reschedule",
                "reminders": reminders,
                "due": due,
            }),
            PlanOperation::RemindersMove { reminders, to_list } => serde_json::json!({
                "action": "reminders_move",
                "reminders": reminders,
                "to_list": to_list,
            }),
            _ => {
                return Err(MacflyError::PlanError(
                    "Operation gehört nicht zum Reminders-Adapter".to_string(),
                ));
            }
        };
        let res: RawMutateResponse = run_jxa(
            "Apple Reminders",
            SCRIPT_REMINDERS_MUTATE,
            &payload,
            self.timeout_secs,
        )?;
        if !res.ok {
            return Err(MacflyError::ScriptError(res.detail));
        }
        Ok(res.detail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(title: &str, start: &str, end: &str) -> CalendarEvent {
        CalendarEvent {
            calendar: "Arbeit".to_string(),
            title: title.to_string(),
            start_at: Some(start.to_string()),
            end_at: Some(end.to_string()),
            all_day: false,
            location: None,
            uid: title.to_string(),
            recurring: false,
        }
    }

    #[test]
    fn overlapping_and_tight_events_are_reported() {
        let mut holiday = event(
            "Urlaub",
            "2026-12-03T00:00:00+01:00",
            "2026-12-03T23:59:59+01:00",
        );
        holiday.all_day = true;
        let (overlaps, tight) = find_conflicts(vec![
            event(
                "A",
                "2026-12-03T14:00:00+01:00",
                "2026-12-03T15:00:00+01:00",
            ),
            event(
                "B",
                "2026-12-03T14:00:00+01:00",
                "2026-12-03T15:00:00+01:00",
            ),
            event("C", "2026-12-03T14:10:00Z", "2026-12-03T14:40:00Z"),
            event(
                "D",
                "2026-12-03T18:00:00+01:00",
                "2026-12-03T19:00:00+01:00",
            ),
            holiday,
        ]);
        let names = |p: &[EventPair]| -> Vec<String> {
            p.iter()
                .map(|p| format!("{}{}", p.first.title, p.second.title))
                .collect()
        };
        assert_eq!(names(&overlaps), ["AB"]);
        assert_eq!(overlaps[0].gap_minutes, -60);
        assert_eq!(names(&tight), ["AC", "BC"]);
    }

    /// Führt ein Leseskript gegen eine nachgebaute App aus; die echte ist nicht erreichbar.
    fn read_with_fake(script: &str, fake: &str, input: serde_json::Value) -> serde_json::Value {
        let script = script.replace("Application(", "fakeApp(");
        assert!(!script.contains("Application("), "erreicht die echte App");
        run_jxa("test", &format!("{fake}\n{script}"), &input, 30).unwrap()
    }

    #[test]
    fn the_calendar_window_includes_running_events_and_ends_at_midnight() {
        const FAKE: &str = r#"
            const t = new Date();
            const on = (d, h) => new Date(t.getFullYear(), t.getMonth(), t.getDate() + d, h || 0);
            const list = [
              ["gestern", on(-1, 9), on(-1, 10), false],
              ["gestern ganztägig", on(-1), on(0), true],
              ["läuft", on(-3), on(2), true],
              ["heute", on(0, 9), on(0, 10), false],
              ["letzter Tag", on(1, 23), on(2, 1), false],
              ["Tag danach", on(2), on(3), true],
              ["Serie über Nacht", on(-8, 22), on(-7, 6), false, "FREQ=DAILY"],
            ].map(([summary, startDate, endDate, alldayEvent, rule]) => ({ summary, startDate, endDate, alldayEvent, rule }));
            const events = list.map((e) => ({ endDate: () => e.endDate, properties: () => ({ ...e, uid: e.summary }) }));
            for (const k of ["summary", "startDate", "endDate", "alldayEvent"]) events[k] = () => list.map((e) => e[k]);
            events.uid = events.summary;
            events.location = events.excludedDates = () => list.map(() => null);
            events.recurrence = () => list.map((e) => e.rule || null);
            const fakeApp = () => ({ calendars: () => [{ name: () => "Büro", events: events }] });
        "#;
        let res = read_with_fake(SCRIPT_CALENDAR, FAKE, serde_json::json!({ "days": 2 }));
        assert_eq!(res["unreadable_calendars"], serde_json::json!([]), "{res}");
        let mut titles: Vec<&str> = res["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["title"].as_str().unwrap())
            .collect();
        titles.sort_unstable();
        assert_eq!(
            titles,
            [
                "Serie über Nacht",
                "Serie über Nacht",
                "Serie über Nacht",
                "heute",
                "letzter Tag",
                "läuft"
            ]
        );
    }

    #[test]
    fn reminders_due_today_are_not_overdue_and_unreadable_lists_are_named() {
        const FAKE: &str = r#"
            const t = new Date();
            const on = (d) => new Date(t.getFullYear(), t.getMonth(), t.getDate() + d);
            const items = [["gestern", on(-1)], ["heute", on(0)], ["eben", new Date(t.getTime() - 1000)], ["ohne", null]];
            const col = (i) => () => items.map((x) => x[i]);
            const open = { name: col(0), id: col(0), dueDate: col(1), creationDate: col(1), priority: () => [] };
            const broken = { name: () => { throw new Error("kaputt"); } };
            const fakeApp = () => ({ lists: () => [["A", open], ["B", broken]].map(([n, o]) => ({ name: () => n, reminders: { whose: () => o } })) });
        "#;
        let res = read_with_fake(SCRIPT_REMINDERS, FAKE, serde_json::json!({}));
        assert_eq!(res["unreadable_lists"], serde_json::json!(["B"]));
        let overdue = |title: &str| {
            let all = res["reminders"].as_array().unwrap();
            all.iter().find(|r| r["title"] == title).unwrap()["overdue"] == true
        };
        assert!(overdue("gestern"));
        assert!(!overdue("heute"));
        assert!(!overdue("ohne"));
    }

    /// Führt nur die reine Rechenfunktion in `osascript` aus, ohne App und ohne Berechtigung.
    fn expand(start: &str, rule: &str, excluded: &[&str], from: &str, to: &str) -> Vec<String> {
        let script = concat!(
            include_str!("../scripts/calendar_common.js"),
            include_str!("../scripts/calendar_rrule.js"),
            "const i = readInput(); const ms = (x) => parseLocal(x).getTime();",
            "JSON.stringify((expandSeries(ms(i.start), i.rule, i.excluded.map(ms), ms(i.from), ms(i.to)) || [])",
            ".map((x) => localIso(new Date(x)).slice(0, 16)));"
        );
        run_jxa(
            "test",
            script,
            &serde_json::json!({
                "start": start, "rule": rule, "excluded": excluded, "from": from, "to": to
            }),
            30,
        )
        .unwrap()
    }

    #[test]
    fn series_expand_to_their_occurrences() {
        // Ausgefallene Vorkommen zählen bei COUNT mit; die Uhrzeit bleibt über die Zeitumstellung gleich.
        assert_eq!(
            expand(
                "2026-10-19T09:00",
                "FREQ=WEEKLY;BYDAY=MO,WE;COUNT=5",
                &["2026-10-21T09:00"],
                "2026-10-20",
                "2027-01-01",
            ),
            ["2026-10-26T09:00", "2026-10-28T09:00", "2026-11-02T09:00"]
        );
        assert_eq!(
            expand(
                "2024-01-31T10:00",
                "FREQ=MONTHLY",
                &[],
                "2024-02-01",
                "2024-06-01",
            ),
            ["2024-03-31T10:00", "2024-05-31T10:00"]
        );
        assert_eq!(
            expand(
                "2024-05-12",
                "FREQ=YEARLY;BYMONTH=5;BYDAY=2SU",
                &[],
                "2026-01-01",
                "2027-12-31",
            ),
            ["2026-05-10T00:00", "2027-05-09T00:00"]
        );
        assert_eq!(
            expand(
                "2026-01-01T10:00",
                "FREQ=DAILY;INTERVAL=2;UNTIL=20260105",
                &[],
                "2026-01-01",
                "2026-02-01",
            ),
            ["2026-01-01T10:00", "2026-01-03T10:00", "2026-01-05T10:00"]
        );
    }
}
