ObjC.import("Foundation");

function readInput() {
  const data = $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile;
  const raw = $.NSString.alloc.initWithDataEncoding(data, $.NSUTF8StringEncoding).js;
  return raw && raw.trim().length > 0 ? JSON.parse(raw) : {};
}

function parseLocal(iso) {
  const p = String(iso).match(/^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})/);
  if (!p) throw new Error("Ungültiger Zeitpunkt: " + iso);
  return new Date(+p[1], +p[2] - 1, +p[3], +p[4], +p[5], 0);
}

(function () {
  const input = readInput();
  const action = String(input.action || "");
  const Calendar = Application("Calendar");

  if (action === "calendar_create_event") {
    const cals = Calendar.calendars();
    let target = null;
    if (input.calendar) {
      const needle = String(input.calendar).toLowerCase();
      for (let i = 0; i < cals.length; i++) {
        if (String(cals[i].name()).toLowerCase() === needle) {
          target = cals[i];
          break;
        }
      }
      if (!target) throw new Error("Kalender nicht gefunden: " + input.calendar);
    } else {
      target = cals[0];
    }
    const props = {
      summary: String(input.title),
      startDate: parseLocal(input.start),
      endDate: parseLocal(input.end),
    };
    if (input.location) props.location = String(input.location);
    if (input.notes) props.description = String(input.notes);
    target.events.push(Calendar.Event(props));
    return JSON.stringify({
      ok: true,
      detail: "Termin '" + input.title + "' angelegt im Kalender '" + target.name() + "'",
    });
  }

  throw new Error("Unbekannte Kalender-Aktion: " + action);
})();
