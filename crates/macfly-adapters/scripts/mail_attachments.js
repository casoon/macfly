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
    return isNaN(d.getTime()) ? null : d.toISOString();
  } catch (_) {
    return null;
  }
}

// Listet Mails mit Anhängen (nur Metadaten) aus den neuesten `scan_limit` Mails eines Postfachs.
(function () {
  const input = readInput();
  const accountFilter = input.account ? String(input.account).toLowerCase() : null;
  const mailboxFilter = input.mailbox ? String(input.mailbox).toLowerCase() : "inbox";
  const from = input.from ? String(input.from).toLowerCase() : null;
  const since = input.since ? new Date(input.since).getTime() : null;
  const exts = (input.ext || []).map((e) => String(e).toLowerCase());
  const allowAccounts = (input.allow_accounts || []).map((s) => String(s).toLowerCase());
  const denyMailboxes = (input.deny_mailboxes || []).map((s) => String(s).toLowerCase());
  const limit = Number(input.limit || 50);
  const scanLimit = Number(input.scan_limit || 200);

  const Mail = Application("Mail");
  const inboxes = {};
  if (mailboxFilter === "inbox") {
    try {
      const mbs = Mail.inbox.mailboxes();
      for (let i = 0; i < mbs.length; i++) {
        inboxes[String(mbs[i].account.name()).toLowerCase()] = String(mbs[i].name()).toLowerCase();
      }
    } catch (_) {}
  }

  const out = [];
  const accounts = Mail.accounts();
  for (let i = 0; i < accounts.length; i++) {
    const accName = String(accounts[i].name());
    const accLower = accName.toLowerCase();
    if (allowAccounts.length > 0 && !allowAccounts.includes(accLower)) continue;
    if (accountFilter && accLower !== accountFilter) continue;

    const mbs = accounts[i].mailboxes();
    for (let j = 0; j < mbs.length; j++) {
      const mbName = String(mbs[j].name());
      const mbLower = mbName.toLowerCase();
      if (denyMailboxes.includes(mbLower)) continue;
      const matches =
        mbLower === mailboxFilter || (mailboxFilter === "inbox" && inboxes[accLower] === mbLower);
      if (!matches) continue;

      let ids = [];
      try {
        ids = mbs[j].messages.id() || [];
      } catch (_) {}
      const toScan = Math.min(ids.length, scanLimit);
      for (let k = 0; k < toScan && out.length < limit; k++) {
        const msg = mbs[j].messages.byId(ids[k]);
        let sender = "";
        try {
          sender = String(msg.sender() || "");
        } catch (_) {}
        if (from && !sender.toLowerCase().includes(from)) continue;
        let date = null;
        try {
          date = isoOrNull(msg.dateReceived());
        } catch (_) {}
        if (since && (!date || new Date(date).getTime() < since)) continue;

        let atts = [];
        try {
          atts = msg.mailAttachments();
        } catch (_) {}
        const items = [];
        for (let a = 0; a < atts.length; a++) {
          let name = "";
          let size = 0;
          let mime = "";
          try { name = String(atts[a].name()); } catch (_) {}
          try { size = Number(atts[a].fileSize()); } catch (_) {}
          try { mime = String(atts[a].mimeType()); } catch (_) {}
          const dot = name.lastIndexOf(".");
          const e = dot >= 0 ? name.slice(dot + 1).toLowerCase() : "";
          if (exts.length > 0 && !exts.includes(e)) continue;
          items.push({ name: name, size_bytes: size, mime_type: mime });
        }
        if (items.length === 0) continue;
        let subject = "(Ohne Betreff)";
        try {
          subject = String(msg.subject() || subject);
        } catch (_) {}
        out.push({
          local_id: String(ids[k]),
          account: accName,
          mailbox: mbName,
          subject: subject,
          sender: sender,
          date_received: date,
          attachments: items,
        });
      }
    }
  }
  return JSON.stringify({ messages: out });
})();
