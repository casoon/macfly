ObjC.import("Foundation");

function readInput() {
  const data = $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile;
  const raw = $.NSString.alloc.initWithDataEncoding(data, $.NSUTF8StringEncoding).js;
  return raw && raw.trim().length > 0 ? JSON.parse(raw) : {};
}

// "JJJJ-MM-TT" (Mitternacht) oder "JJJJ-MM-TTTHH:MM[:SS]", immer lokale Zeit.
function parseLocal(iso) {
  const p = String(iso).match(/^(\d{4})-(\d{2})-(\d{2})(?:T(\d{2}):(\d{2})(?::(\d{2}))?)?$/);
  if (!p) throw new Error("Ungültiges Datum: " + iso);
  return new Date(+p[1], +p[2] - 1, +p[3], +(p[4] || 0), +(p[5] || 0), +(p[6] || 0));
}

(function () {
  const input = readInput();
  const action = String(input.action || "");
  const Reminders = Application("Reminders");

  if (action === "reminders_create") {
    const targetList = input.list ? findList(input.list) : Reminders.defaultList();
    const props = { name: String(input.title || "Aufgabe") };
    if (input.notes) props.body = String(input.notes);
    if (input.due) props[input.due.length > 10 ? "dueDate" : "alldayDueDate"] = parseLocal(input.due);
    if (input.priority) props.priority = input.priority;
    if (input.flagged) props.flagged = true;
    const rem = Reminders.Reminder(props);
    targetList.reminders.push(rem);
    return JSON.stringify({
      ok: true,
      detail: "Erinnerung '" + props.name + "' erstellt in Liste '" + targetList.name() + "'",
    });
  }

  // Erinnerung per ID suchen und gegen den Titel prüfen (IDs können sich ändern).
  function resolve(ref) {
    const rem = Reminders.reminders.byId(String(ref.id));
    if (!rem.exists()) throw new Error("nicht gefunden: " + ref.title);
    if (String(rem.name()) !== String(ref.title)) {
      throw new Error("Titel stimmt nicht mehr überein: " + ref.title);
    }
    return rem;
  }

  function findList(name) {
    const lists = Reminders.lists();
    const needle = String(name).toLowerCase();
    for (let i = 0; i < lists.length; i++) {
      if (String(lists[i].name()).toLowerCase() === needle) return lists[i];
    }
    throw new Error("Liste nicht gefunden: " + name);
  }

  function each(refs, fn) {
    let done = 0;
    const failed = [];
    for (const ref of refs || []) {
      try {
        fn(resolve(ref), ref);
        done++;
      } catch (e) {
        failed.push(e.message);
      }
    }
    return { done: done, failed: failed };
  }

  function report(label, r) {
    return JSON.stringify({
      ok: r.failed.length === 0,
      detail: r.done + " Erinnerung(en) " + label + (r.failed.length ? "; fehlgeschlagen: " + r.failed.join("; ") : ""),
    });
  }

  if (action === "reminders_complete") {
    const r = each(input.reminders, (rem) => {
      rem.completed = Boolean(input.completed);
    });
    return report(input.completed ? "abgeschlossen" : "wieder geöffnet", r);
  }

  if (action === "reminders_reschedule") {
    const due = parseLocal(input.due);
    const r = each(input.reminders, (rem) => {
      rem.dueDate = due;
    });
    return report("verschoben auf " + input.due, r);
  }

  if (action === "reminders_move") {
    const target = findList(input.to_list);
    const r = each(input.reminders, (rem) => {
      Reminders.move(rem, { to: target });
    });
    return report("in Liste '" + input.to_list + "' verschoben", r);
  }

  throw new Error("Unbekannte Reminders-Aktion: " + action);
})();
