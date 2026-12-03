ObjC.import("Foundation");

function readInput() {
  const data = $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile;
  const raw = $.NSString.alloc.initWithDataEncoding(data, $.NSUTF8StringEncoding).js;
  return raw && raw.trim().length > 0 ? JSON.parse(raw) : {};
}

// Apple Mail's own inbox name per account ("INBOX", "Posteingang", ...), keyed
// by lower-case account name, so a mailbox filter of "inbox" also finds
// localized inboxes such as Exchange's.
function inboxNames(Mail) {
  const map = {};
  try {
    const mbs = Mail.inbox.mailboxes();
    for (let i = 0; i < mbs.length; i++) {
      try {
        map[String(mbs[i].account.name()).toLowerCase()] = String(mbs[i].name()).toLowerCase();
      } catch (_) {}
    }
  } catch (_) {}
  return map;
}

function mailboxMatches(filter, mbLower, accLower, inboxes) {
  return mbLower === filter || (filter === "inbox" && inboxes[accLower] === mbLower);
}

function readStatusOf(msg) {
  try {
    return Boolean(msg.readStatus());
  } catch (_) {
    return true;
  }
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

// The columns every scanned message needs, each read for the whole mailbox in one Apple Event.
// Returns null (caller falls back to per-message reads) if any column fails or its length
// does not match the id column.
function readColumns(mb, n) {
  try {
    const cols = {
      subject: mb.messages.subject(),
      sender: mb.messages.sender(),
      read: mb.messages.readStatus(),
      flagged: mb.messages.flaggedStatus(),
      date: mb.messages.dateReceived(),
    };
    for (const key in cols) {
      if (!cols[key] || cols[key].length !== n) return null;
    }
    return cols;
  } catch (_) {
    return null;
  }
}

(function () {
  const input = readInput();
  const accountFilter = input.account ? String(input.account).toLowerCase() : null;
  const mailboxFilter = input.mailbox ? String(input.mailbox).toLowerCase() : "inbox";
  const unreadOnly = Boolean(input.unread_only);
  const query = input.query ? String(input.query).toLowerCase() : null;
  const allowAccounts = (input.allow_accounts || []).map((s) => String(s).toLowerCase());
  const denyMailboxes = (input.deny_mailboxes || []).map((s) => String(s).toLowerCase());
  const limit = Number(input.limit || 25);
  const scanLimit = Number(input.scan_limit || 150);
  const withUnsubscribe = Boolean(input.with_unsubscribe);
  const withMessageId = input.with_message_id !== false;
  const onlyIds =
    input.only_ids && input.only_ids.length > 0
      ? new Set(input.only_ids.map((s) => String(s)))
      : null;

  const Mail = Application("Mail");
  const out = [];
  const accounts = Mail.accounts();
  const inboxes = mailboxFilter === "inbox" ? inboxNames(Mail) : {};

  for (let i = 0; i < accounts.length; i++) {
    const acc = accounts[i];
    const accName = String(acc.name());
    const accLower = accName.toLowerCase();

    if (allowAccounts.length > 0 && !allowAccounts.includes(accLower)) continue;
    if (accountFilter && accLower !== accountFilter) continue;

    const mbs = acc.mailboxes();
    for (let j = 0; j < mbs.length; j++) {
      const mb = mbs[j];
      const mbName = String(mb.name());
      const mbLower = mbName.toLowerCase();

      if (denyMailboxes.includes(mbLower)) continue;
      if (
        mailboxFilter !== "*" &&
        !mailboxMatches(mailboxFilter, mbLower, accLower, inboxes)
      ) {
        continue;
      }

      // Fetch all message ids in one Apple Event (newest first, same order as
      // the index). Addressing messages by index makes Mail re-resolve the whole
      // mailbox per access (~1 s each on large mailboxes); by id it is ~ms.
      let ids = [];
      try {
        ids = mb.messages.id() || [];
      } catch (_) {
        ids = [];
      }
      if (ids.length === 0) continue;

      const toScan = Math.min(ids.length, scanLimit);

      // Which positions to look at: the newest `toScan`, or just the requested ids.
      let positions = [];
      if (onlyIds) {
        for (let k = 0; k < ids.length; k++) if (onlyIds.has(String(ids[k]))) positions.push(k);
      } else {
        for (let k = 0; k < toScan; k++) positions.push(k);
      }

      // Read whole columns (one Apple Event each, ~4 s for 40,000 messages) instead of ~5 events
      // per scanned message (~100 ms each under load). A column costs by mailbox size, not by
      // scan size, so small scans of big mailboxes stay on the per-message path. `messageId`
      // is never read as a column (Mail fetches every header: minutes on 40,000 messages).
      let cols = null;
      if (!onlyIds && (toScan >= 250 || toScan * 100 >= ids.length)) {
        cols = readColumns(mb, ids.length);
      }

      // A search on the per-message path still reads subject and sender as columns.
      let subjects = null;
      let senders = null;
      if (query && !cols && !onlyIds) {
        try {
          subjects = mb.messages.subject();
          senders = mb.messages.sender();
          if (subjects.length !== ids.length || senders.length !== ids.length) {
            subjects = null;
            senders = null;
          }
        } catch (_) {
          subjects = null;
          senders = null;
        }
      }
      if (cols) {
        subjects = cols.subject;
        senders = cols.sender;
      }

      for (const k of positions) {
        const msg = mb.messages.byId(ids[k]);

        // Without column data, check the cheap unread filter before fetching
        // subject and sender.
        let isRead = cols ? Boolean(cols.read[k]) : subjects ? null : readStatusOf(msg);
        if (unreadOnly && isRead) continue;

        let subject = "(Ohne Betreff)";
        let sender = "";
        if (subjects) {
          subject = String(subjects[k] || "(Ohne Betreff)");
          sender = String(senders[k] || "");
        } else {
          try {
            subject = String(msg.subject() || "(Ohne Betreff)");
          } catch (_) {}
          try {
            sender = String(msg.sender() || "");
          } catch (_) {}
        }

        if (
          query &&
          !subject.toLowerCase().includes(query) &&
          !sender.toLowerCase().includes(query)
        ) {
          continue;
        }

        if (isRead === null) {
          isRead = readStatusOf(msg);
          if (unreadOnly && isRead) continue;
        }

        const localId = String(ids[k]);
        let rfcId = null;
        let dateRecv = null;
        let flagged = false;
        if (withMessageId) {
          try {
            const mid = msg.messageId();
            if (mid) rfcId = String(mid);
          } catch (_) {}
        }
        if (cols) {
          dateRecv = isoOrNull(cols.date[k]);
          flagged = Boolean(cols.flagged[k]);
        } else {
          try {
            dateRecv = isoOrNull(msg.dateReceived());
          } catch (_) {}
          try {
            flagged = Boolean(msg.flaggedStatus());
          } catch (_) {}
        }

        let hasUnsubscribe = null;
        if (withUnsubscribe) {
          // Whole-header read per message (~15 ms), no body is loaded.
          try {
            hasUnsubscribe = /^list-unsubscribe:/im.test(String(msg.allHeaders()));
          } catch (_) {}
        }

        out.push({
          local_id: localId,
          rfc_message_id: rfcId,
          account: accName,
          mailbox: mbName,
          subject: subject,
          sender: sender,
          date_received: dateRecv,
          read: isRead,
          flagged: flagged,
          has_unsubscribe: hasUnsubscribe,
        });

        if (!onlyIds && out.length >= limit * 2) break;
      }
    }
  }

  out.sort((a, b) => {
    const ad = a.date_received || "";
    const bd = b.date_received || "";
    return bd.localeCompare(ad);
  });

  return JSON.stringify({
    total_matched: out.length,
    messages: limit > 0 ? out.slice(0, limit) : out,
  });
})();
