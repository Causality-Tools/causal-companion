// Spike S4 diagnostics: a plain script, not bundled, that reports by asking to navigate (the core logs
// the address and refuses it), so it works when the bundle never runs and when IPC fails.
(function () {
  window.__diagRan = true;
  var sent = 0;
  function report(kind, detail) {
    if (sent++ > 20) return;
    try {
      location.assign("tauri://localhost/__diag?" + encodeURIComponent(kind + ": " + String(detail).slice(0, 1500)));
    } catch (e) {}
  }
  window.addEventListener(
    "error",
    function (e) {
      var t = e.target && e.target.tagName ? " target=" + e.target.tagName + " " + (e.target.src || e.target.href) : "";
      report("error", (e.message || "") + " @" + (e.filename || "") + ":" + e.lineno + ":" + e.colno + t);
    },
    true,
  );
  window.addEventListener("unhandledrejection", function (e) {
    report("rejection", e.reason && e.reason.stack ? e.reason.stack : e.reason);
  });
  document.addEventListener("securitypolicyviolation", function (e) {
    report("csp", e.effectiveDirective + " blocked=" + e.blockedURI + " at " + e.sourceFile + ":" + e.lineNumber + " " + e.sample);
  });
  setTimeout(function () {
    var t = window.__TAURI_INTERNALS__;
    if (!t) return report("no_tauri", "no __TAURI_INTERNALS__");
    t.invoke("spike_note", { kind: "diag", detail: '"the plain script reached the core"', atMs: 0 }).then(
      function () {},
      function (e) {
        report("invoke_failed", e);
      },
    );
  }, 2000);
})();
