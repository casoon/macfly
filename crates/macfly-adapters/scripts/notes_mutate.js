ObjC.import("Foundation");

function readInput() {
  const data = $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile;
  const raw = $.NSString.alloc.initWithDataEncoding(data, $.NSUTF8StringEncoding).js;
  return raw && raw.trim().length > 0 ? JSON.parse(raw) : {};
}

function escapeHtml(text) {
  return String(text)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/\n/g, "<br>");
}

function findAccount(Notes, accountName) {
  const accounts = Notes.accounts();
  if (!accountName) return accounts[0];
  for (let i = 0; i < accounts.length; i++) {
    if (fold(accounts[i].name()) === fold(accountName)) return accounts[i];
  }
  throw new Error("Notes-Account nicht gefunden: " + accountName);
}

// Sucht nach Pfad, sonst nach Name, und prüft den gefundenen Ordner gegen das Profil.
function findFolder(acc, spec, scope) {
  const idx = buildFolderIndex(acc);
  const id = idx.byPath[fold(spec)] || idx.byName[fold(spec)];
  if (!id) throw new Error("Ordner nicht gefunden: " + spec);
  requireAllowed(scope, String(acc.name()), idx.pathById[id]);
  return { folder: idx.byId[id], path: idx.pathById[id] };
}

// Übergeordneter Ordner: gesperrt darf er nicht sein, in `allow_folders` stehen muss er nicht.
function findParent(acc, spec, scope) {
  return findFolder(acc, spec, { allow_accounts: scope.allow_accounts, deny_folders: scope.deny_folders });
}

// Der Plan nennt den Ordner beim Namen, geschrieben wird über die ID: Beides muss zusammenpassen.
function requireSameFolder(path, named) {
  const leaf = path.split("/").pop();
  if (fold(named) !== fold(path) && fold(named) !== fold(leaf)) {
    throw new Error(
      "Ordner-ID gehört zu '" + path + "', im Plan steht '" + named + "' — nichts geändert"
    );
  }
}

function findFolderById(Notes, folderId) {
  const accounts = Notes.accounts();
  for (let i = 0; i < accounts.length; i++) {
    const folders = accounts[i].folders();
    for (let j = 0; j < folders.length; j++) {
      if (String(folders[j].id()) === String(folderId)) {
        return { folder: folders[j], account: accounts[i] };
      }
    }
  }
  throw new Error("Ordner-ID nicht gefunden: " + folderId);
}

function findNoteById(Notes, noteId) {
  const accounts = Notes.accounts();
  for (let i = 0; i < accounts.length; i++) {
    const folders = accounts[i].folders();
    for (let j = 0; j < folders.length; j++) {
      const f = folders[j];
      if (f.notes.length === 0) continue;
      const ids = f.notes.id();
      const idx = ids.indexOf(noteId);
      if (idx !== -1) return { note: f.notes[idx], folder: f, account: accounts[i] };
    }
  }
  throw new Error("Notiz nicht gefunden: " + noteId);
}

function main(input, Notes) {
  const action = String(input.action || "");
  const scope = input.scope;

  if (action === "notes_create") {
    const acc = findAccount(Notes, input.account);
    const folder = findFolder(acc, input.folder, scope).folder;
    const html = "<h1>" + escapeHtml(input.title) + "</h1><div>" + escapeHtml(input.body) + "</div>";
    const note = Notes.Note({ body: html });
    folder.notes.push(note);
    return JSON.stringify({
      ok: true,
      detail: "Notiz '" + input.title + "' erstellt in '" + folder.name() + "'",
    });
  }

  if (action === "notes_append") {
    const found = findNoteById(Notes, input.note_id);
    requireAllowed(scope, String(found.account.name()), pathOf(found.account, found.folder));
    if (scope.skip_password_protected && found.note.passwordProtected()) {
      throw scopeError("Passwortgeschützte Notiz ist laut Profil gesperrt");
    }
    // Anhängen heißt hier: den ganzen Text neu setzen. Anhänge stehen nicht im Text und gingen verloren.
    if (found.note.attachments.length > 0) {
      throw new Error("Notiz hat Anhänge, sie gingen beim Ergänzen verloren — nichts geändert");
    }
    const existing = String(found.note.body() || "");
    found.note.body = existing + "<div><br></div><div>" + escapeHtml(input.text) + "</div>";
    return JSON.stringify({
      ok: true,
      detail: "Text an Notiz '" + found.note.name() + "' angehängt",
    });
  }

  if (action === "notes_move") {
    const found = findNoteById(Notes, input.note_id);
    requireAllowed(scope, String(found.account.name()), pathOf(found.account, found.folder));
    const destAcc = input.destination_account
      ? findAccount(Notes, input.destination_account)
      : found.account;
    const destFolder = findFolder(destAcc, input.destination_folder, scope).folder;
    Notes.move(found.note, { to: destFolder });
    return JSON.stringify({
      ok: true,
      detail: "Notiz '" + found.note.name() + "' verschoben nach '" + input.destination_folder + "'",
    });
  }

  if (action === "notes_move_folder_contents") {
    const src = findFolderById(Notes, input.source_folder_id);
    const srcPath = pathOf(src.account, src.folder);
    requireAllowed(scope, String(src.account.name()), srcPath);
    requireSameFolder(srcPath, input.source_folder_path);
    const destAcc = input.destination_account
      ? findAccount(Notes, input.destination_account)
      : src.account;
    const destFolder = findFolder(destAcc, input.destination_folder_path, scope).folder;

    if (String(src.folder.id()) === String(destFolder.id())) {
      return JSON.stringify({
        ok: true,
        detail: "Quell- und Zielordner identisch ('" + input.source_folder_path + "') — übersprungen",
      });
    }

    const total = src.folder.notes.length;
    if (total === 0) {
      return JSON.stringify({
        ok: true,
        detail: "0 Notizen in '" + input.source_folder_path + "' (bereits leer)",
      });
    }

    let moved = 0;
    for (let k = total - 1; k >= 0; k--) {
      Notes.move(src.folder.notes[k], { to: destFolder });
      moved++;
    }
    const remaining = src.folder.notes.length;
    return JSON.stringify({
      ok: true,
      detail:
        moved +
        " Notizen verschoben: '" +
        input.source_folder_path +
        "' → '" +
        input.destination_folder_path +
        "' (verbleibend: " +
        remaining +
        ")",
    });
  }

  if (action === "notes_create_folder") {
    const acc = findAccount(Notes, input.account);
    const parent = input.parent_folder ? findParent(acc, input.parent_folder, scope) : null;
    const fullPath = parent ? parent.path + "/" + String(input.name) : String(input.name);
    requireAllowed(scope, String(acc.name()), fullPath);
    if (buildFolderIndex(acc).byPath[fold(fullPath)]) {
      return JSON.stringify({
        ok: true,
        detail: "Ordner '" + fullPath + "' existiert bereits",
      });
    }
    const newFolder = Notes.Folder({ name: String(input.name) });
    if (parent) {
      parent.folder.folders.push(newFolder);
    } else {
      acc.folders.push(newFolder);
    }
    return JSON.stringify({
      ok: true,
      detail: "Ordner '" + fullPath + "' erstellt",
    });
  }

  if (action === "notes_delete_empty_folder") {
    const found = findFolderById(Notes, input.folder_id);
    const f = found.folder;
    const targetId = String(f.id());
    const path = pathOf(found.account, f);
    requireAllowed(scope, String(found.account.name()), path);
    requireSameFolder(path, input.folder_name);
    if (f.notes.length > 0) {
      throw new Error(
        "Ordner '" + f.name() + "' ist nicht leer (" + f.notes.length + " Notizen) — Abbruch!"
      );
    }
    // Prüfe aktive Unterordner direkt über container().id() statt gecachtem f.folders.length
    const allFolders = found.account.folders();
    let activeChildren = 0;
    for (let j = 0; j < allFolders.length; j++) {
      try {
        const c = allFolders[j].container();
        if (c && c.id && String(c.id()) === targetId) activeChildren++;
      } catch (_) {
        throw new Error(
          "Ort des Ordners '" + allFolders[j].name() + "' ist nicht bestimmbar, er könnte in '" + f.name() + "' liegen — Abbruch!"
        );
      }
    }
    if (activeChildren > 0) {
      throw new Error(
        "Ordner '" + f.name() + "' hat noch " + activeChildren + " aktive Unterordner — Abbruch!"
      );
    }
    Notes.delete(f);
    return JSON.stringify({
      ok: true,
      detail: "Leeren Ordner '" + input.folder_name + "' gelöscht",
    });
  }

  throw new Error("Unbekannte Notes-Aktion: " + action);
}

function run() {
  try {
    return main(readInput(), Application("Notes"));
  } catch (e) {
    if (!e.scopeDenied) throw e;
    return JSON.stringify({ ok: false, denied: true, detail: e.message });
  }
}
