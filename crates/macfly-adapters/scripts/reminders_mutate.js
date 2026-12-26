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
    if (input.remind_at) {
      createWithOwnAlarm(targetList);
      return JSON.stringify({
        ok: true,
        detail: "Erinnerung '" + input.title + "' erstellt in Liste '" + targetList.name() + "'",
      });
    }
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

  // Per Scripting sind Fälligkeit und Benachrichtigung immer derselbe Zeitpunkt; nur EventKit trennt sie.
  function createWithOwnAlarm(list) {
    ObjC.import("EventKit");
    const store = $.EKEventStore.alloc.init;
    requireRemindersAccess(store);
    const at = parseLocal(input.remind_at);
    const rem = $.EKReminder.reminderWithEventStore(store);
    rem.calendar = store.calendarWithIdentifier($(list.id()));
    rem.title = $(String(input.title));
    if (input.notes) rem.notes = $(String(input.notes));
    if (input.priority) rem.priority = input.priority;
    rem.dueDateComponents = dateComponents(input.due);
    rem.addAlarm($.EKAlarm.alarmWithAbsoluteDate($.NSDate.dateWithTimeIntervalSince1970(at.getTime() / 1000)));
    const error = $();
    if (!store.saveReminderCommitError(rem, true, error)) {
      throw new Error("Erinnerung nicht angelegt: " + ObjC.unwrap(error.localizedDescription));
    }
    try {
      const id = ObjC.unwrap(rem.calendarItemIdentifier);
      // EventKit kennt keine Markierung.
      if (input.flagged) Reminders.reminders.byId("x-apple-reminder://" + id).flagged = true;
      if (!hasAlarm(id, at)) throw new Error("Erinnerungen hat den Zeitpunkt nicht übernommen");
    } catch (e) {
      // Keine halbe Erinnerung: ohne die geplante Benachrichtigung wieder entfernen.
      const removed = store.removeReminderCommitError(rem, true, $());
      throw new Error(
        (removed ? "Erinnerung nicht angelegt: " : "Erinnerung unvollständig angelegt, bitte in Erinnerungen prüfen: ") + e.message
      );
    }
  }

  // EventKit braucht neben der Automation eine eigene Berechtigung; beim ersten Mal fragt macOS nach.
  function requireRemindersAccess(store) {
    const REMINDERS = 1;
    const status = () => Number($.EKEventStore.authorizationStatusForEntityType(REMINDERS));
    if (status() === 0) {
      store.requestFullAccessToRemindersWithCompletion(() => {});
      for (let i = 0; i < 40 && status() === 0; i++) delay(0.5);
    }
    if (status() !== 3) {
      throw new Error(
        "Für `remind_at` braucht dein Terminal Zugriff auf Erinnerungen: Systemeinstellungen → Datenschutz & Sicherheit → Erinnerungen. Danach den Plan neu anlegen."
      );
    }
  }

  function dateComponents(iso) {
    const d = parseLocal(iso);
    const c = $.NSDateComponents.alloc.init;
    c.year = d.getFullYear();
    c.month = d.getMonth() + 1;
    c.day = d.getDate();
    if (iso.length > 10) {
      c.hour = d.getHours();
      c.minute = d.getMinutes();
    }
    return c;
  }

  // Liest mit neuem Store, damit der gespeicherte Stand zählt.
  function hasAlarm(id, at) {
    const saved = $.EKEventStore.alloc.init.calendarItemWithIdentifier($(id));
    if (saved.isNil() || saved.alarms.isNil()) return false;
    for (let i = 0; i < Number(saved.alarms.count); i++) {
      const date = saved.alarms.objectAtIndex(i).absoluteDate;
      if (!date.isNil() && Math.round(Number(date.timeIntervalSince1970)) === at.getTime() / 1000) return true;
    }
    return false;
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
