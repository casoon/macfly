ObjC.import("Foundation");

function readInput() {
  const data = $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile;
  const raw = $.NSString.alloc.initWithDataEncoding(data, $.NSUTF8StringEncoding).js;
  return raw && raw.trim().length > 0 ? JSON.parse(raw) : {};
}

// Importiert eine Charge von Dateien in Apple Fotos (Duplikate prüft Fotos selbst).
(function () {
  const input = readInput();
  const Photos = Application("Photos");
  let album = null;
  if (input.album) {
    const name = String(input.album);
    const found = Photos.albums.whose({ name: name })();
    // Fotos ignoriert die Eigenschaft `name` beim Anlegen (Album hieße "Neues Album"); `named` greift.
    album = found.length > 0 ? found[0] : Photos.make({ new: "album", named: name });
  }
  const files = (input.files || []).map((f) => Path(String(f)));
  const opts = { skipCheckDuplicates: false };
  if (album) opts.into = album;
  const items = Photos.import(files, opts);
  return JSON.stringify({ ok: true, imported: items ? items.length : 0 });
})();
