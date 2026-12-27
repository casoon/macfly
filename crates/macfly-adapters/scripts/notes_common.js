// Ordner eines Accounts mit vollem Pfad.
function buildFolderIndex(acc) {
  const folders = acc.folders();
  const meta = {};
  const byId = {};
  for (let j = 0; j < folders.length; j++) {
    const f = folders[j];
    const id = String(f.id());
    let parentId = null;
    let unknown = false;
    try {
      const c = f.container();
      if (c && c.id) parentId = String(c.id());
    } catch (_) {
      unknown = true;
    }
    meta[id] = { id, name: String(f.name()), parentId, unknown };
    byId[id] = f;
  }
  const pathById = {};
  const byPath = {};
  const byName = {};
  for (const id of Object.keys(meta)) {
    const parts = [];
    const seen = new Set();
    let unknown = false;
    let cur = meta[id];
    while (cur && !seen.has(cur.id)) {
      seen.add(cur.id);
      parts.unshift(cur.name);
      unknown = unknown || cur.unknown;
      cur = cur.parentId && meta[cur.parentId] ? meta[cur.parentId] : null;
    }
    // Ohne bekannten Elternordner könnte er unter einem gesperrten liegen: kein Pfad heißt gesperrt.
    pathById[id] = unknown ? null : parts.join("/");
    byPath[fold(parts.join("/"))] = id;
    const name = fold(meta[id].name);
    if (!byName[name]) byName[name] = id;
  }
  return { byId, pathById, byPath, byName };
}

// Dieselbe Regel wie `NotesScopeConfig::is_folder_allowed`: Sperren gelten auf jeder Ebene.
function folderAllowed(scope, path) {
  if (!path) return false;
  if ((scope.deny_folders || []).some((d) => isWithin(path, d))) return false;
  const allow = scope.allow_folders || [];
  const leaf = String(path).split("/").pop();
  return allow.length === 0 || allow.some((a) => fold(a) === fold(path) || fold(a) === fold(leaf));
}

function pathOf(acc, folder) {
  const path = buildFolderIndex(acc).pathById[String(folder.id())];
  if (!path) throw scopeError("Ort des Ordners '" + folder.name() + "' ist nicht bestimmbar");
  return path;
}

function scopeError(message) {
  const e = new Error(message);
  e.scopeDenied = true;
  return e;
}

// Prüft den Ort, den Notizen wirklich meldet, nicht den aus dem Plan.
function requireAllowed(scope, account, path) {
  if (!accountAllowed(scope.allow_accounts, account)) {
    throw scopeError("Notes-Account '" + account + "' ist im Profil nicht freigegeben");
  }
  if (!folderAllowed(scope, path)) {
    throw scopeError("Ordner '" + path + "' ist im Profil gesperrt");
  }
}
