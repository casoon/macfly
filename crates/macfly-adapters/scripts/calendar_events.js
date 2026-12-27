const SKIP_SYSTEM_CALS = new Set([
  "deutsche feiertage",
  "geburtstage",
  "siri-vorschläge",
  "geplante erinnerungen",
  "birthdays",
  "siri suggestions",
  "scheduled reminders",
]);

// Details nur für passende Termine lesen: Jede Eigenschaft kostet rund 20 ms je Termin, auch gesammelt.
function readDetails(events, indexes, total) {
  const pick = (p) => ({
    title: p.summary,
    end: p.endDate,
    allDay: p.alldayEvent,
    location: p.location,
    uid: p.uid,
    excluded: p.excludedDates,
  });
  const out = {};
  if (indexes.length * 4 < total) {
    for (const i of indexes) out[i] = pick(events[i].properties());
    return out;
  }
  const cols = {
    summary: events.summary(),
    endDate: events.endDate(),
    alldayEvent: events.alldayEvent(),
    location: events.location(),
    uid: events.uid(),
    excludedDates: events.excludedDates(),
  };
  for (const i of indexes) {
    out[i] = pick(Object.fromEntries(Object.entries(cols).map(([k, v]) => [k, v[i]])));
  }
  return out;
}

(function () {
  const input = readInput();
  const days = Number(input.days || 7);
  const calendarFilter = input.calendar ? String(input.calendar).toLowerCase() : null;
  const limit = Number(input.limit ?? 50);

  const now = new Date();
  // Fenster nach Kalendertagen (Tage mit Zeitumstellung haben 23 oder 25 Stunden), Ende ausgeschlossen.
  const day = (offset) => new Date(now.getFullYear(), now.getMonth(), now.getDate() + offset).getTime();
  const startMs = day(0);
  const endMs = day(days);
  // Früher begonnene Termine können noch laufen. Weiter zurück zu suchen wäre zu langsam.
  const fromMs = day(-31);

  const Calendar = Application("Calendar");
  const cals = Calendar.calendars();
  const out = [];
  const unreadable = [];
  const unexpanded = [];

  for (let i = 0; i < cals.length; i++) {
    const cal = cals[i];
    const calName = String(cal.name());
    const calLower = calName.toLowerCase();

    if (calendarFilter) {
      if (calLower !== calendarFilter) continue;
    } else if (SKIP_SYSTEM_CALS.has(calLower)) {
      continue;
    }

    try {
      const starts = (cal.events.startDate() || []).map((d) => (d ? d.getTime() : NaN));
      const rules = cal.events.recurrence() || [];
      const near = (ms) => ms >= fromMs && ms < endMs;
      const stillRunning = (j, hits) => {
        const end = cal.events[j].endDate();
        return Boolean(end) && hits.some((ms) => ms + end.getTime() - starts[j] > startMs);
      };

      const candidates = [];
      starts.forEach((ms, j) => {
        if (isNaN(ms)) return;
        const hits = rules[j] ? expandSeries(ms, rules[j], [], fromMs, endMs - 1) : near(ms) ? [ms] : [];
        if (hits === null || hits.some((x) => x >= startMs) || (hits.length > 0 && stillRunning(j, hits))) {
          candidates.push(j);
        }
      });
      if (candidates.length === 0) continue;
      const details = readDetails(cal.events, candidates, starts.length);

      // Einzeln geänderte Vorkommen teilen UID und Regel mit ihrer Serie; die Serie beginnt zuerst.
      const series = {};
      for (const j of candidates) {
        if (!rules[j]) continue;
        const uid = String(details[j].uid);
        series[uid] = (series[uid] || []).concat(j).sort((a, b) => starts[a] - starts[b]);
      }

      for (const j of candidates) {
        const d = details[j];
        const group = rules[j] ? series[String(d.uid)] : [j];
        let times = near(starts[j]) ? [starts[j]] : [];
        if (rules[j] && group[0] === j) {
          const skip = (d.excluded || []).map((x) => x.getTime()).concat(group.slice(1).map((k) => starts[k]));
          const all = expandSeries(starts[j], rules[j], skip, fromMs, endMs - 1);
          if (all === null) unexpanded.push(String(d.title || "(Ohne Titel)"));
          else times = all;
        }
        const s = new Date(starts[j]);
        const e = d.end;
        const midnight = (x) => Date.UTC(x.getFullYear(), x.getMonth(), x.getDate());
        const span = e ? Math.round((midnight(e) - midnight(s)) / 86400000) : 0;
        for (const ms of times) {
          const at = new Date(ms);
          const endAt = e
            ? new Date(at.getFullYear(), at.getMonth(), at.getDate() + span, e.getHours(), e.getMinutes(), e.getSeconds())
            : null;
          if (ms < startMs && !(endAt && endAt.getTime() > startMs)) continue;
          out.push({
            ms: ms,
            event: {
              calendar: calName,
              title: String(d.title || "(Ohne Titel)"),
              start_at: localIso(at),
              end_at: endAt ? localIso(endAt) : null,
              all_day: Boolean(d.allDay),
              location: d.location ? String(d.location) : null,
              uid: String(d.uid || ""),
              recurring: Boolean(rules[j]),
            },
          });
        }
      }
    } catch (_) {
      unreadable.push(calName);
    }
  }

  out.sort((a, b) => a.ms - b.ms);
  const events = out.map((x) => x.event);

  return JSON.stringify({
    total_matched: events.length,
    events: limit > 0 ? events.slice(0, limit) : events,
    unreadable_calendars: unreadable,
    unexpanded_series: unexpanded,
  });
})();
