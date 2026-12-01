use macfly_core::error::MacflyError;
use macfly_core::model::{CalendarEvent, ReminderItem};
use macfly_core::plan::PlanOperation;
use serde::{Deserialize, Serialize};

use crate::jxa::run_jxa;

const SCRIPT_CALENDAR: &str = include_str!("../scripts/calendar_events.js");
const SCRIPT_REMINDERS: &str = include_str!("../scripts/reminders_list.js");
const SCRIPT_CALENDAR_MUTATE: &str = include_str!("../scripts/calendar_mutate.js");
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
}

#[derive(Debug, Serialize)]
pub struct RemindersListResult {
    pub schema_version: String,
    pub total_matched: usize,
    pub returned: usize,
    pub reminders: Vec<ReminderItem>,
    pub lists: Vec<ListSummary>,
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
}

#[derive(Debug, Deserialize)]
struct RawCalendarResponse {
    total_matched: usize,
    events: Vec<CalendarEvent>,
}

#[derive(Debug, Deserialize)]
struct RawRemindersResponse {
    total_matched: usize,
    reminders: Vec<ReminderItem>,
    #[serde(default)]
    lists: Vec<ListSummary>,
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
        })
    }
}

impl CalendarAdapter {
    /// Überschneidungen und Termine ohne Puffer in den nächsten `days` Tagen (nur lesend, Ganztägiges zählt nicht).
    pub fn conflicts(&self, days: u32) -> Result<CalendarConflicts, MacflyError> {
        let res = CalendarAdapter::new(self.timeout_secs.max(240)).events(days, None, 0)?;
        let mut timed: Vec<(i64, i64, CalendarEvent)> = res
            .events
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
        Ok(CalendarConflicts {
            schema_version: "1.0".to_string(),
            days,
            overlaps,
            tight,
        })
    }

    pub fn execute_operation(&self, op: &PlanOperation) -> Result<String, MacflyError> {
        let PlanOperation::CalendarCreateEvent {
            calendar,
            title,
            start,
            end,
            location,
            notes,
        } = op
        else {
            return Err(MacflyError::PlanError(
                "Operation gehört nicht zum Kalender-Adapter".to_string(),
            ));
        };
        let res: RawMutateResponse = run_jxa(
            "Apple Calendar",
            SCRIPT_CALENDAR_MUTATE,
            &serde_json::json!({
                "action": "calendar_create_event",
                "calendar": calendar,
                "title": title,
                "start": start,
                "end": end,
                "location": location,
                "notes": notes,
            }),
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
            PlanOperation::RemindersCreate { list, title, notes } => serde_json::json!({
                "action": "reminders_create",
                "list": list,
                "title": title,
                "notes": notes,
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
