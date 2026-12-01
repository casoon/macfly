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
  // 1 = nur Touch ID, 2 = Touch ID, Apple Watch oder Anmeldepasswort
  const policy = input.allow_password ? 2 : 1;
  if (!ctx.canEvaluatePolicyError(policy, Ref())) {
    return JSON.stringify({ available: false, approved: false });
  }
  let done = false;
  let approved = false;
  ctx.evaluatePolicyLocalizedReasonReply(policy, String(input.reason || "macfly"), function (ok) {
    approved = ok === true;
    done = true;
  });
  const loop = $.NSRunLoop.currentRunLoop;
  while (!done) {
    loop.runModeBeforeDate($.NSDefaultRunLoopMode, $.NSDate.dateWithTimeIntervalSinceNow(0.1));
  }
  return JSON.stringify({ available: true, approved: approved });
})();
