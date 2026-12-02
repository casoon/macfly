ObjC.import("Foundation");

function readInput() {
  const data = $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile;
  const raw = $.NSString.alloc.initWithDataEncoding(data, $.NSUTF8StringEncoding).js;
  return raw && raw.trim().length > 0 ? JSON.parse(raw) : {};
}

function findMailbox(Mail, accountName, mailboxName) {
  const accounts = Mail.accounts();
  const accNeedle = String(accountName).toLowerCase();
  const mbNeedle = String(mailboxName).toLowerCase();
  for (let i = 0; i < accounts.length; i++) {
    if (String(accounts[i].name()).toLowerCase() !== accNeedle) continue;
    const mbs = accounts[i].mailboxes();
    for (let j = 0; j < mbs.length; j++) {
      if (String(mbs[j].name()).toLowerCase() === mbNeedle) {
        return { account: accounts[i], mailbox: mbs[j] };
      }
    }
  }
  throw new Error("Postfach nicht gefunden: " + accountName + "/" + mailboxName);
}

// Message ids are global in Apple Mail: byId resolves the message wherever it
// lives in a few ms, while a whose() id filter scans the whole mailbox (seconds
// on large ones). Accept the message only if it really sits in the given
// mailbox: either it reports that mailbox itself, or (e.g. a Gmail label next
// to "All Mail") its id is in the mailbox's id column.
function findMessage(found, localId) {
  const id = Number(localId);
  const notFound = new Error("Mail nicht gefunden: " + localId);
  if (!Number.isInteger(id)) throw notFound;
  const msg = found.mailbox.messages.byId(id);
  if (!msg.exists()) throw notFound;
  let sameMailbox = false;
  try {
    const own = msg.mailbox;
    sameMailbox =
      String(own.name()) === String(found.mailbox.name()) &&
      String(own.account.name()) === String(found.account.name());
  } catch (_) {
    sameMailbox = false;
  }
  if (!sameMailbox) {
    let ids = [];
    try {
      ids = found.mailbox.messages.id() || [];
    } catch (_) {}
    if (ids.indexOf(id) === -1) throw notFound;
  }
  return msg;
}

// Gegenprobe: Die Mail mit dieser ID muss den erwarteten Betreff haben, sonst wird sie nicht angefasst.
// Eine ID allein kann eine fremde Mail treffen (erfundene oder veraltete ID).
function normSubject(s) {
  const t = String(s || "").replace(/\s+/g, " ").trim();
  return t === "(Ohne Betreff)" ? "" : t;
}
function checkSubject(msg, expected, id) {
  let actual = "";
  try {
    actual = msg.subject();
  } catch (_) {}
  if (normSubject(actual) !== normSubject(expected)) {
    throw new Error("Betreff passt nicht zur ID " + id + " (Mail unverändert gelassen)");
  }
}

(function () {
  const input = readInput();
  const Mail = Application("Mail");
  const action = String(input.action || "");

  if (action === "mail_create_draft") {
    let bodyText = String(input.body || "");

    // Single Point of Truth: Signatur direkt aus Apple Mail oder Inline-Override
    let sigObj = null;
    if (input.signature_source === "apple-mail") {
      try {
        const sigs = Mail.signatures();
        if (sigs.length > 0) {
          if (input.signature_name) {
            const needle = String(input.signature_name).toLowerCase();
            for (let s = 0; s < sigs.length; s++) {
              if (String(sigs[s].name()).toLowerCase() === needle) {
                sigObj = sigs[s];
                break;
              }
            }
          } else {
            sigObj = sigs[0];
          }
        }
      } catch (_) {}
    } else if (input.signature_source === "inline" && input.signature_text) {
      bodyText = bodyText + "\n\n" + String(input.signature_text);
    }

    const msg = Mail.OutgoingMessage({
      subject: String(input.subject || ""),
      content: bodyText,
      visible: true,
    });
    Mail.outgoingMessages.push(msg);

    const toList = input.to || [];
    for (let i = 0; i < toList.length; i++) {
      msg.toRecipients.push(Mail.Recipient({ address: String(toList[i]) }));
    }
    const ccList = input.cc || [];
    for (let i = 0; i < ccList.length; i++) {
      msg.ccRecipients.push(Mail.Recipient({ address: String(ccList[i]) }));
    }

    if (sigObj) {
      try {
        msg.messageSignature = sigObj;
      } catch (_) {}
    }

    // Bewusst NUR als Entwurf geöffnet — KEIN msg.send()!
    return JSON.stringify({
      ok: true,
      detail:
        "Mail-Entwurf erstellt (Betreff: '" +
        input.subject +
        "', Empfänger: " +
        toList.join(", ") +
        ", Signatur: " +
        (sigObj ? sigObj.name() : input.signature_source) +
        ") — bereit zur Prüfung in Apple Mail",
    });
  }

  if (action === "mail_mark_read") {
    const found = findMailbox(Mail, input.account, input.mailbox);
    const msg = findMessage(found, input.local_id);
    checkSubject(msg, input.expected_subject, input.local_id);
    msg.readStatus = Boolean(input.read);
    return JSON.stringify({
      ok: true,
      detail:
        "Mail " + input.local_id + " als " + (input.read ? "gelesen" : "ungelesen") + " markiert",
    });
  }

  if (action === "mail_move") {
    const src = findMailbox(Mail, input.account, input.from_mailbox);
    const dst = findMailbox(Mail, input.account, input.to_mailbox);
    const one = findMessage(src, input.local_id);
    checkSubject(one, input.expected_subject, input.local_id);
    Mail.move(one, { to: dst.mailbox });
    return JSON.stringify({
      ok: true,
      detail:
        "Mail " + input.local_id + " verschoben: " + input.from_mailbox + " → " + input.to_mailbox,
    });
  }

  if (action === "mail_create_mailbox") {
    const accounts = Mail.accounts();
    const accNeedle = String(input.account).toLowerCase();
    let account = null;
    for (let i = 0; i < accounts.length; i++) {
      if (String(accounts[i].name()).toLowerCase() === accNeedle) account = accounts[i];
    }
    if (!account) throw new Error("Konto nicht gefunden: " + input.account);
    const needle = String(input.name).toLowerCase();
    const mbs = account.mailboxes();
    for (let j = 0; j < mbs.length; j++) {
      if (String(mbs[j].name()).toLowerCase() === needle) {
        return JSON.stringify({
          ok: true,
          detail: "Postfach '" + input.name + "' existiert bereits in " + input.account,
        });
      }
    }
    account.mailboxes.push(Mail.Mailbox({ name: String(input.name) }));
    return JSON.stringify({
      ok: true,
      detail: "Postfach '" + input.name + "' in " + input.account + " angelegt",
    });
  }

  if (action === "mail_flag") {
    const found = findMailbox(Mail, input.account, input.mailbox);
    let done = 0;
    const failed = [];
    for (const ref of input.messages || []) {
      try {
        const msg = findMessage(found, ref.local_id);
        checkSubject(msg, ref.subject, ref.local_id);
        msg.flaggedStatus = Boolean(input.flagged);
        done++;
      } catch (e) {
        failed.push(ref.local_id + ": " + e.message);
      }
    }
    return JSON.stringify({
      ok: failed.length === 0,
      detail:
        done + " Mail(s) " + (input.flagged ? "markiert" : "ohne Markierung") +
        (failed.length ? "; fehlgeschlagen: " + failed.join("; ") : ""),
    });
  }

  if (action === "mail_move_batch") {
    const src = findMailbox(Mail, input.account, input.from_mailbox);
    const dst = findMailbox(Mail, input.account, input.to_mailbox);
    let done = 0;
    const failed = [];
    // Erst alle prüfen, dann in EINEM Aufruf verschieben: einzeln dauert jede Mail mehrere
    // Sekunden (IMAP), als Stapel läuft es in einem Zug.
    const ready = [];
    for (const ref of input.messages || []) {
      try {
        const msg = findMessage(src, ref.local_id);
        checkSubject(msg, ref.subject, ref.local_id);
        ready.push({ ref: ref, msg: msg });
      } catch (e) {
        failed.push(ref.local_id + ": " + e.message);
      }
    }
    try {
      if (ready.length > 0) Mail.move(ready.map((r) => r.msg), { to: dst.mailbox });
      done = ready.length;
    } catch (_) {
      for (const r of ready) {
        try {
          Mail.move(r.msg, { to: dst.mailbox });
          done++;
        } catch (e) {
          failed.push(r.ref.local_id + ": " + e.message);
        }
      }
    }
    return JSON.stringify({
      ok: failed.length === 0,
      detail:
        done + " Mail(s) verschoben: " + input.from_mailbox + " → " + input.to_mailbox +
        (failed.length ? "; fehlgeschlagen: " + failed.join("; ") : ""),
    });
  }

  if (action === "mail_save_attachments") {
    const found = findMailbox(Mail, input.account, input.mailbox);
    const fm = $.NSFileManager.defaultManager;
    const dir = String(input.destination);
    fm.createDirectoryAtPathWithIntermediateDirectoriesAttributesError($(dir), true, $(), null);
    const exts = (input.ext || []).map((e) => String(e).toLowerCase());
    const saved = [];
    const failed = [];
    // Nie überschreiben: bei vorhandenem Namen " (2)", " (3)" … anhängen.
    function freePath(name) {
      const clean = name.replace(/[\/:]/g, "_");
      const dot = clean.lastIndexOf(".");
      const stem = dot > 0 ? clean.slice(0, dot) : clean;
      const ext = dot > 0 ? clean.slice(dot) : "";
      let candidate = dir + "/" + clean;
      let n = 2;
      while (fm.fileExistsAtPath($(candidate))) {
        candidate = dir + "/" + stem + " (" + n + ")" + ext;
        n++;
      }
      return candidate;
    }
    for (const ref of input.messages || []) {
      const id = ref.local_id;
      try {
        const msg = findMessage(found, id);
        checkSubject(msg, ref.subject, id);
        const atts = msg.mailAttachments();
        for (let i = 0; i < atts.length; i++) {
          const name = String(atts[i].name());
          const dot = name.lastIndexOf(".");
          const e = dot >= 0 ? name.slice(dot + 1).toLowerCase() : "";
          if (exts.length > 0 && !exts.includes(e)) continue;
          const target = freePath(name);
          Mail.save(atts[i], { in: Path(target) });
          saved.push(target);
        }
      } catch (e) {
        failed.push(id + ": " + e.message);
      }
    }
    return JSON.stringify({
      ok: failed.length === 0,
      detail:
        saved.length + " Anhang/Anhänge gespeichert in " + dir +
        (failed.length ? "; fehlgeschlagen: " + failed.join("; ") : ""),
      saved: saved,
    });
  }

  throw new Error("Unbekannte Mail-Aktion: " + action);
})();
