ObjC.import("Foundation");

function readInput() {
  const data = $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile;
  const raw = $.NSString.alloc.initWithDataEncoding(data, $.NSUTF8StringEncoding).js;
  return raw && raw.trim().length > 0 ? JSON.parse(raw) : {};
}

function isoOrNull(val) {
  if (!val) return null;
  try {
    const d = new Date(val);
    if (isNaN(d.getTime())) return null;
    return d.toISOString();
  } catch (_) {
    return null;
  }
}

// Fälligkeit in lokaler Zeit: Ganztägiges liegt auf Mitternacht und fiele in UTC auf den Vortag.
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

(function () {
  const input = readInput();
  const listFilter = input.list ? String(input.list).toLowerCase() : null;
  const overdueOnly = Boolean(input.overdue_only);
  const limit = Number(input.limit ?? 50);

  const nowMs = Date.now();
  const today = new Date();
  const todayMs = new Date(today.getFullYear(), today.getMonth(), today.getDate()).getTime();
  // Ganztägiges liegt auf Mitternacht und ist erst am nächsten Tag überfällig.
  const isOverdue = (d) =>
    d.getHours() + d.getMinutes() + d.getSeconds() === 0 ? d.getTime() < todayMs : d.getTime() < nowMs;
  const Reminders = Application("Reminders");
  const lists = Reminders.lists();
  const out = [];
  const listSummaries = [];
  const unreadable = [];

  for (let i = 0; i < lists.length; i++) {
    const lst = lists[i];
    const listName = String(lst.name());
    if (listFilter && listName.toLowerCase() !== listFilter) continue;

    // Batch property fetch on open reminders (3 Apple Events per list instead of N*3)
    const open = lst.reminders.whose({ completed: false });
    let names = [];
    let ids = [];
    let dues = [];
    try {
      names = open.name() || [];
      if (names.length > 0) {
        ids = open.id() || [];
        dues = open.dueDate() || [];
      }
    } catch (_) {
      unreadable.push(listName);
      continue;
    }
    listSummaries.push({ name: listName, open_count: names.length });
    if (names.length === 0) continue;

    let created = [];
    try {
      created = open.creationDate() || [];
    } catch (_) {
      created = new Array(names.length).fill(null);
    }

    let priorities = [];
    try {
      priorities = open.priority() || [];
    } catch (_) {
      priorities = new Array(names.length).fill(0);
    }

    for (let j = 0; j < names.length; j++) {
      const title = String(names[j] || "(Ohne Titel)");
      let due = null;
      let overdue = false;
      if (dues[j]) {
        due = localIso(dues[j]);
        overdue = isOverdue(dues[j]);
      }
      if (overdueOnly && !overdue) continue;

      out.push({
        id: String(ids[j] || ""),
        list: listName,
        created_at: isoOrNull(created[j]),
        title: title,
        due_at: due,
        overdue: overdue,
        priority: Number(priorities[j] || 0),
      });
    }
  }

  out.sort((a, b) => {
    if (a.overdue !== b.overdue) return a.overdue ? -1 : 1;
    return (a.due_at || "9999").localeCompare(b.due_at || "9999");
  });

  return JSON.stringify({
    total_matched: out.length,
    lists: listSummaries,
    unreadable_lists: unreadable,
    reminders: limit > 0 ? out.slice(0, limit) : out,
  });
})();
