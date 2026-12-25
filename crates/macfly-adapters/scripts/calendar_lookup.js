(function () {
  const input = readInput();
  const Calendar = Application("Calendar");

  if (input.action === "list") {
    let hasDefault = false;
    return JSON.stringify(
      Calendar.calendars().map((c) => {
        const writable = Boolean(c.writable());
        const isDefault = writable && !hasDefault;
        hasDefault = hasDefault || writable;
        return { name: String(c.name()), writable: writable, default: isDefault };
      })
    );
  }

  // Titel der geplanten Termine, die es im Zielkalender mit gleichem Beginn schon gibt.
  if (input.action === "duplicates") {
    const found = [];
    const columns = {};
    for (const ev of input.events) {
      const cal = writableCalendar(Calendar, ev.calendar);
      const name = String(cal.name());
      columns[name] = columns[name] || cal.events.startDate().map((d) => (d ? d.getTime() : NaN));
      const start = parseLocal(ev.start).getTime();
      const twin = columns[name].some(
        (ms, i) => ms === start && String(cal.events[i].summary()) === String(ev.title)
      );
      if (twin) found.push({ calendar: name, title: ev.title, start: ev.start });
    }
    return JSON.stringify(found);
  }

  throw new Error("Unbekannte Kalender-Abfrage: " + input.action);
})();
