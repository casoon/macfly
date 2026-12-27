// Vergleich von Namen: die Apps liefern Umlaute oft zerlegt, die Config zusammengesetzt.
// Gleiche Regeln wie `macfly_core::names`.
function fold(s) {
  return String(s).normalize("NFC").toLowerCase();
}

// Ob `path` der Ordner `parent` ist oder darin liegt; `parent` zählt auf jeder Ebene.
function isWithin(path, parent) {
  const p = fold(parent).trim().replace(/^\/+|\/+$/g, "");
  return p !== "" && ("/" + fold(path) + "/").includes("/" + p + "/");
}

function accountAllowed(allowAccounts, account) {
  const allow = allowAccounts || [];
  return allow.length === 0 || allow.some((a) => fold(a) === fold(account));
}
