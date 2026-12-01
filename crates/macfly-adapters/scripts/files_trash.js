ObjC.import("Foundation");

function readInput() {
  const data = $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile;
  const raw = $.NSString.alloc.initWithDataEncoding(data, $.NSUTF8StringEncoding).js;
  return raw && raw.trim().length > 0 ? JSON.parse(raw) : {};
}

(function () {
  const input = readInput();
  const Finder = Application("Finder");
  const moved = [];
  const failed = [];
  for (const p of input.paths || []) {
    try {
      Finder.delete(Path(String(p)));
      moved.push(p);
    } catch (e) {
      failed.push(p + ": " + e);
    }
  }
  return JSON.stringify({
    ok: failed.length === 0,
    detail:
      moved.length + " in den Papierkorb gelegt" +
      (failed.length ? "; fehlgeschlagen: " + failed.join("; ") : ""),
  });
})();
