ObjC.import("Foundation");

function readInput() {
  const data = $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile;
  const raw = $.NSString.alloc.initWithDataEncoding(data, $.NSUTF8StringEncoding).js;
  return raw && raw.trim().length > 0 ? JSON.parse(raw) : {};
}

// "JJJJ-MM-TT" (Mitternacht) oder "JJJJ-MM-TTTHH:MM[:SS]", immer lokale Zeit.
function parseLocal(iso) {
  const p = String(iso).match(/^(\d{4})-(\d{2})-(\d{2})(?:T(\d{2}):(\d{2})(?::(\d{2}))?)?$/);
  if (!p) throw new Error("Ungültiger Zeitpunkt: " + iso);
  return new Date(+p[1], +p[2] - 1, +p[3], +(p[4] || 0), +(p[5] || 0), +(p[6] || 0));
}

// Lokale Zeit mit Abstand zu UTC, z. B. "2026-12-03T14:00:00+01:00".
function localIso(d) {
  const two = (n) => String(n).padStart(2, "0");
  const off = -d.getTimezoneOffset();
  const abs = Math.abs(off);
  return (
    d.getFullYear() + "-" + two(d.getMonth() + 1) + "-" + two(d.getDate()) +
    "T" + two(d.getHours()) + ":" + two(d.getMinutes()) + ":" + two(d.getSeconds()) +
    (off < 0 ? "-" : "+") + two(Math.floor(abs / 60)) + ":" + two(abs % 60)
  );
}

// Kalender nach Name; ohne Namen der erste beschreibbare (Calendar kennt keinen Standardkalender).
function writableCalendar(Calendar, name) {
  const cals = Calendar.calendars();
  if (!name) {
    const first = cals.find((c) => c.writable());
    if (!first) throw new Error("Kein beschreibbarer Kalender vorhanden");
    return first;
  }
  const needle = String(name).toLowerCase();
  const hits = cals.filter((c) => String(c.name()).toLowerCase() === needle);
  if (hits.length === 0) throw new Error("Kalender nicht gefunden: " + name);
  const target = hits.find((c) => c.writable());
  if (!target) throw new Error("Kalender ist schreibgeschützt: " + name);
  return target;
}
