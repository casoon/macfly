ObjC.import("Foundation");
ObjC.import("LocalAuthentication");

function readInput() {
  const data = $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile;
  const raw = $.NSString.alloc.initWithDataEncoding(data, $.NSUTF8StringEncoding).js;
  return raw && raw.trim().length > 0 ? JSON.parse(raw) : {};
}

(function () {
  const input = readInput();
  const ctx = $.LAContext.alloc.init;
  // 1 = deviceOwnerAuthenticationWithBiometrics: nur Touch ID, kein Passwort-Fallback
  if (!ctx.canEvaluatePolicyError(1, Ref())) {
    return JSON.stringify({ available: false, approved: false });
  }
  let done = false;
  let approved = false;
  ctx.evaluatePolicyLocalizedReasonReply(1, String(input.reason || "macfly"), function (ok) {
    approved = ok === true;
    done = true;
  });
  const loop = $.NSRunLoop.currentRunLoop;
  while (!done) {
    loop.runModeBeforeDate($.NSDefaultRunLoopMode, $.NSDate.dateWithTimeIntervalSinceNow(0.1));
  }
  return JSON.stringify({ available: true, approved: approved });
})();
