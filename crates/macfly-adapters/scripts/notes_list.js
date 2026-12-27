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

(function () {
  const input = readInput();
  const accountFilter = input.account ? fold(input.account) : null;
  const folderFilter = input.folder ? fold(input.folder) : null;
  const query = input.query ? fold(input.query) : null;
  const skipProtected = input.skip_password_protected !== false;
  const limit = Number(input.limit || 0);

  const Notes = Application("Notes");
  const out = [];
  const accounts = Notes.accounts();

  for (let i = 0; i < accounts.length; i++) {
    const acc = accounts[i];
    const accName = String(acc.name());
    if (!accountAllowed(input.allow_accounts, accName)) continue;
    if (accountFilter && fold(accName) !== accountFilter) continue;

    const idx = buildFolderIndex(acc);

    for (const fId of Object.keys(idx.byId)) {
      const f = idx.byId[fId];
      const fName = String(f.name());
      const fPath = idx.pathById[fId];

      if (!folderAllowed(input, fPath)) continue;
      if (folderFilter && fold(fName) !== folderFilter && fold(fPath) !== folderFilter) continue;

      const count = f.notes.length;
      if (count === 0) continue;

      const ids = f.notes.id();
      const names = f.notes.name();
      const created = f.notes.creationDate();
      const modified = f.notes.modificationDate();
      let protectedFlags = [];
      try {
        protectedFlags = f.notes.passwordProtected();
      } catch (_) {
        protectedFlags = new Array(count).fill(false);
      }

      for (let k = 0; k < count; k++) {
        const isProtected = Boolean(protectedFlags[k]);
        if (skipProtected && isProtected) continue;

        const title = String(names[k] || "(Ohne Titel)");
        if (query && !fold(title).includes(query)) continue;

        out.push({
          id: String(ids[k]),
          title: title,
          account: accName,
          folder: fName,
          folder_path: fPath,
          created_at: isoOrNull(created[k]),
          modified_at: isoOrNull(modified[k]),
          password_protected: isProtected,
          attachment_count: 0,
        });
      }
    }
  }

  out.sort((a, b) => {
    const am = a.modified_at || "";
    const bm = b.modified_at || "";
    return bm.localeCompare(am);
  });

  const sliced = limit > 0 ? out.slice(0, limit) : out;
  return JSON.stringify({
    total_matched: out.length,
    notes: sliced,
  });
})();
