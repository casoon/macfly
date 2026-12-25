(function () {
  const input = readInput();
  const action = String(input.action || "");
  const Calendar = Application("Calendar");

  // Letzter Tag eines ganztägigen Termins: So speichert Calendar das Ende selbst.
  function endOfDay(iso) {
    const d = parseLocal(iso);
    return new Date(d.getFullYear(), d.getMonth(), d.getDate(), 23, 59, 59);
  }

  function hasAlert(event, a) {
    return event.displayAlarms().some((x) => {
      const date = x.triggerDate();
      if (a.at) return Boolean(date) && date.getTime() === parseLocal(a.at).getTime();
      return !date && x.triggerInterval() === -a.minutes_before;
    });
  }

  // Ergänzt fehlende Hinweise. Den Standard-Hinweis des Kalenders legt Calendar selbst an,
  // ein gleicher käme sonst doppelt.
  function addAlerts(event, alerts) {
    for (const a of alerts || []) {
      if (hasAlert(event, a)) continue;
      const props = a.at ? { triggerDate: parseLocal(a.at) } : { triggerInterval: -a.minutes_before };
      event.displayAlarms.push(Calendar.DisplayAlarm(props));
      if (!hasAlert(event, a)) throw new Error("Calendar hat einen Hinweis nicht übernommen");
    }
  }

  if (action === "calendar_create_event") {
    const target = writableCalendar(Calendar, input.calendar);
    const props = {
      summary: String(input.title),
      startDate: parseLocal(input.start),
      endDate: input.all_day ? endOfDay(input.end || input.start) : parseLocal(input.end),
    };
    if (input.all_day) props.alldayEvent = true;
    if (input.location) props.location = String(input.location);
    if (input.notes) props.description = String(input.notes);
    if (input.url) props.url = String(input.url);
    if (input.recurrence) props.recurrence = String(input.recurrence);
    const created = Calendar.Event(props);
    target.events.push(created);
    const uid = String(created.uid());
    const event = target.events.byId(uid);
    const wanted = (input.alerts || []).length;
    try {
      addAlerts(event, input.alerts);
    } catch (e) {
      // Kein halber Termin: ohne die geplanten Hinweise wieder entfernen.
      Calendar.delete(event);
      throw new Error("Termin nicht angelegt, Hinweise fehlgeschlagen: " + e.message);
    }
    return JSON.stringify({
      ok: true,
      detail:
        "Termin '" + input.title + "' angelegt im Kalender '" + target.name() + "'" +
        (wanted ? " mit " + wanted + " Hinweis(en)" : "") + " (uid: " + uid + ")",
    });
  }

  // Termin per UID suchen und absichern: Titel, Eindeutigkeit, Serie, Teilnehmer.
  function resolve() {
    const cal = writableCalendar(Calendar, input.calendar);
    const event = cal.events.byId(String(input.uid));
    if (!event.exists()) throw new Error("Termin nicht gefunden: " + input.title);
    if (String(event.summary()) !== String(input.title)) {
      throw new Error("Titel stimmt nicht mehr überein: " + input.title);
    }
    if (event.attendees.length > 0) {
      throw new Error("Termin hat Teilnehmer, eine Änderung würde Nachrichten auslösen. Bitte in Calendar ändern: " + input.title);
    }
    if (event.recurrence()) {
      if (!input.whole_series) {
        throw new Error("Termin gehört zu einer Serie; nur mit `whole_series: true` (gilt für alle Vorkommen): " + input.title);
      }
      if (cal.events.whose({ uid: String(input.uid) }).length > 1) {
        throw new Error("Serie mit einzeln geänderten Vorkommen, bitte in Calendar ändern: " + input.title);
      }
    }
    return event;
  }

  if (action === "calendar_update_event") {
    const event = resolve();
    if (input.start || input.end) {
      const allDay = Boolean(event.alldayEvent());
      if (allDay !== String(input.start || input.end).length <= 10) {
        throw new Error(allDay ? "Termin ist ganztägig: Zeiten als JJJJ-MM-TT" : "Termin ist nicht ganztägig: Zeiten als JJJJ-MM-TTTHH:MM");
      }
      const oldStart = event.startDate();
      const oldEnd = event.endDate();
      const start = input.start ? parseLocal(input.start) : oldStart;
      let end = oldEnd;
      if (input.end) end = allDay ? endOfDay(input.end) : parseLocal(input.end);
      else if (allDay) {
        const days = Math.round((oldEnd.getTime() - oldStart.getTime()) / 86400000) - 1;
        end = new Date(start.getFullYear(), start.getMonth(), start.getDate() + days, 23, 59, 59);
      } else end = new Date(start.getTime() + (oldEnd.getTime() - oldStart.getTime()));
      if (end.getTime() <= start.getTime()) throw new Error("Ende liegt nicht nach dem Beginn: " + input.title);
      // Reihenfolge so, dass der Beginn nie nach dem Ende liegt.
      if (start.getTime() >= oldEnd.getTime()) {
        event.endDate = end;
        event.startDate = start;
      } else {
        event.startDate = start;
        event.endDate = end;
      }
    }
    if (input.location != null) event.location = String(input.location);
    if (input.notes != null) event.description = String(input.notes);
    if (input.url != null) event.url = String(input.url);
    addAlerts(event, input.alerts);
    if (input.new_title) event.summary = String(input.new_title);
    return JSON.stringify({ ok: true, detail: "Termin '" + input.title + "' geändert" });
  }

  if (action === "calendar_delete_event") {
    const event = resolve();
    const rule = event.recurrence();
    // Bei Serien entfernt `delete` nur das erste Vorkommen: vorher auf dieses eine kürzen.
    if (rule) {
      event.recurrence = String(rule).match(/FREQ=[A-Z]+/)[0] + ";COUNT=1";
      if (!/COUNT=1(;|$)/.test(String(event.recurrence()))) {
        throw new Error("Serie lässt sich nicht löschen, bitte in Calendar löschen: " + input.title);
      }
    }
    Calendar.delete(event);
    if (event.exists()) {
      throw new Error("Termin wurde nicht vollständig gelöscht, bitte in Calendar prüfen: " + input.title);
    }
    return JSON.stringify({ ok: true, detail: "Termin '" + input.title + "' gelöscht" });
  }

  throw new Error("Unbekannte Kalender-Aktion: " + action);
})();
