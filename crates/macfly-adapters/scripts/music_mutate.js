ObjC.import("Foundation");

function readInput() {
  const data = $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile;
  const raw = $.NSString.alloc.initWithDataEncoding(data, $.NSUTF8StringEncoding).js;
  return raw && raw.trim().length > 0 ? JSON.parse(raw) : {};
}

(function () {
  const input = readInput();
  const action = String(input.action || "");
  const Music = Application("Music");

  if (action === "music_playlist_add") {
    const name = String(input.playlist || "");
    const lib = Music.libraryPlaylists[0];
    const missing = [];
    const tracks = [];
    // Erst alle Titel suchen: Fehlen alle, soll keine leere Playlist entstehen.
    for (const id of new Set((input.track_ids || []).map(String))) {
      const hits = lib.tracks.whose({ persistentID: id })();
      if (hits.length === 0) missing.push(id);
      else tracks.push({ id: id, track: hits[0] });
    }
    if (tracks.length === 0) {
      throw new Error("Keine der " + missing.length + " Titel-IDs ist in der Mediathek. Nichts wurde geschrieben.");
    }
    let created = false;
    let found = Music.userPlaylists.whose({ name: name })();
    let target;
    if (found.length === 0) {
      target = Music.make({ new: "playlist", withProperties: { name: name } });
      created = true;
    } else {
      if (found.length > 1 || input.allow_existing !== true) {
        throw new Error(
          "Playlist '" + name + "' existiert bereits (" + found.length + "x, " +
            found[0].tracks.length + " Titel im ersten Treffer). Nichts wurde geschrieben. " +
            "Anderen Namen wählen oder bewusst mit allow_existing=true erweitern."
        );
      }
      target = found[0];
    }
    // Schon enthaltene Titel überspringen, damit ein zweiter Lauf nach einem Abbruch nichts verdoppelt.
    const present = new Set(created ? [] : (target.tracks.persistentID() || []).map(String));
    let added = 0;
    for (const t of tracks) {
      if (present.has(t.id)) continue;
      Music.duplicate(t.track, { to: target });
      added++;
    }
    let detail =
      (created ? "Playlist '" + name + "' angelegt, " : "Playlist '" + name + "': ") +
      added + " Titel hinzugefügt";
    if (added < tracks.length) detail += ", " + (tracks.length - added) + " schon enthalten";
    if (missing.length > 0) detail += " (" + missing.length + " ID(s) nicht in der Mediathek)";
    return JSON.stringify({ ok: true, detail: detail });
  }

  throw new Error("Unbekannte Music-Aktion: " + action);
})();
