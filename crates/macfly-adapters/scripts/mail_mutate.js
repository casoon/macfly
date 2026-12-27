ObjC.import("Foundation");

function readInput() {
  const data = $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile;
  const raw = $.NSString.alloc.initWithDataEncoding(data, $.NSUTF8StringEncoding).js;
  return raw && raw.trim().length > 0 ? JSON.parse(raw) : {};
}

function findMailbox(Mail, accountName, mailboxName) {
  const accounts = Mail.accounts();
  const accNeedle = fold(accountName);
  const mbNeedle = fold(mailboxName);
  for (let i = 0; i < accounts.length; i++) {
    if (fold(accounts[i].name()) !== accNeedle) continue;
    const mbs = accounts[i].mailboxes();
    for (let j = 0; j < mbs.length; j++) {
      if (fold(mbs[j].name()) === mbNeedle) {
        return { account: accounts[i], mailbox: mbs[j] };
      }
    }
  }
  throw new Error("Postfach nicht gefunden: " + accountName + "/" + mailboxName);
}

// Absender eines Kontos: Name und erste Adresse.
function senderOf(Mail, accountName) {
  const acc = Mail.accounts().find((a) => fold(a.name()) === fold(accountName));
  if (!acc) throw new Error("Konto nicht gefunden: " + accountName);
  const address = (acc.emailAddresses() || [])[0];
  if (!address) throw new Error("Konto hat keine Absenderadresse: " + accountName);
  const name = String(acc.fullName() || "").trim();
  return name ? name + " <" + address + ">" : String(address);
}

// Message ids are global in Apple Mail: byId resolves the message wherever it
// lives in a few ms, while a whose() id filter scans the whole mailbox (seconds
// on large ones). Accept the message only if it really sits in the given
// mailbox: either it reports that mailbox itself, or (e.g. a Gmail label next
// to "All Mail") its id is in the mailbox's id column.
function findMessage(found, localId) {
  const id = Number(localId);
  const notFound = new Error("Mail nicht gefunden: " + localId);
  notFound.notFound = true;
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
            const needle = fold(input.signature_name);
            for (let s = 0; s < sigs.length; s++) {
              if (fold(sigs[s].name()) === needle) {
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

    const props = {
      subject: String(input.subject || ""),
      content: bodyText,
      visible: true,
    };
    if (input.account) props.sender = senderOf(Mail, input.account);
    const msg = Mail.OutgoingMessage(props);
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
    const accNeedle = fold(input.account);
    let account = null;
    for (let i = 0; i < accounts.length; i++) {
      if (fold(accounts[i].name()) === accNeedle) account = accounts[i];
    }
    if (!account) throw new Error("Konto nicht gefunden: " + input.account);
    const needle = fold(input.name);
    const mbs = account.mailboxes();
    for (let j = 0; j < mbs.length; j++) {
      if (fold(mbs[j].name()) === needle) {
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

  // Nur lesend: Betreffe für die Gegenprobe geschwärzter Betreffe (siehe `restore_subjects`).
  if (action === "mail_subjects") {
    const found = findMailbox(Mail, input.account, input.mailbox);
    const subjects = {};
    for (const id of input.ids || []) {
      try {
        subjects[id] = String(findMessage(found, id).subject() || "");
      } catch (_) {}
    }
    return JSON.stringify({ ok: true, detail: "", subjects: subjects });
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
    const moved = [];
    const failed = [];
    const missing = [];
    const unclear = [];
    // Erst alle prüfen, dann in EINEM Aufruf verschieben: einzeln dauert jede Mail mehrere
    // Sekunden (IMAP), als Stapel läuft es in einem Zug.
    const ready = [];
    for (const ref of input.messages || []) {
      try {
        const msg = findMessage(src, ref.local_id);
        checkSubject(msg, ref.subject, ref.local_id);
        ready.push({ ref: ref, msg: msg });
      } catch (e) {
        // `unclear`: Diese Mails kann ein abgebrochener Lauf noch verschoben haben.
        if (e.notFound && (input.unclear || []).includes(ref.local_id)) missing.push(ref.local_id);
        else failed.push(ref.local_id + ": " + e.message);
      }
    }
    try {
      if (ready.length > 0) Mail.move(ready.map((r) => r.msg), { to: dst.mailbox });
      moved.push(...ready.map((r) => r.ref.local_id));
    } catch (_) {
      for (const r of ready) {
        try {
          Mail.move(r.msg, { to: dst.mailbox });
          moved.push(r.ref.local_id);
        } catch (e) {
          // Der Sammelaufruf kann sie vor seinem Abbruch noch verschoben haben.
          unclear.push(r.ref.local_id);
          failed.push(r.ref.local_id + ": " + e.message);
        }
      }
    }
    return JSON.stringify({
      ok: failed.length === 0,
      detail:
        moved.length + " Mail(s) verschoben: " + input.from_mailbox + " → " + input.to_mailbox +
        (missing.length ? "; nicht mehr im Quellpostfach: " + missing.length : "") +
        (failed.length ? "; fehlgeschlagen: " + failed.join("; ") : ""),
      moved: moved.concat(missing),
      unclear: unclear,
    });
  }

  if (action === "mail_save_attachments") {
    const found = findMailbox(Mail, input.account, input.mailbox);
    const fm = $.NSFileManager.defaultManager;
    const dir = String(input.destination);
    fm.createDirectoryAtPathWithIntermediateDirectoriesAttributesError($(dir), true, $(), null);
    const exts = (input.ext || []).map((e) => fold(e));
    const saved = [];
    const failed = [];
    // Nie überschreiben: bei vorhandenem Namen " (2)", " (3)" … anhängen.
    function freePath(name) {
      // Kein führender Punkt: Ein Anhang soll nicht als versteckte Datei (`.zshrc`) landen.
      const clean = name.replace(/[\/:]/g, "_").replace(/^\.+/, "_");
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
