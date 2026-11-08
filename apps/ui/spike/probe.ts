// Loads before the editor's modules, so what fails while they load is still reported to the core.
import { invoke } from "@tauri-apps/api/core";

const started = performance.now();
export function note(kind: string, detail: unknown) {
  void invoke("spike_note", { kind, detail: JSON.stringify(detail), atMs: Math.round(performance.now() - started) }).catch(
    () => {},
  );
}

document.addEventListener("securitypolicyviolation", (e) =>
  note("csp", {
    directive: e.effectiveDirective || e.violatedDirective,
    blocked: e.blockedURI,
    sample: e.sample,
    source: e.sourceFile,
    line: e.lineNumber,
    disposition: e.disposition,
  }),
);
window.addEventListener(
  "error",
  (e) => {
    const t = e.target as { tagName?: string; src?: string; href?: string } | null;
    if (t && t !== (window as unknown) && t.tagName) note("load_error", { tag: t.tagName, src: t.src ?? t.href });
    else note("error", { message: e.message, source: e.filename, line: e.lineno, col: e.colno });
  },
  true,
);
window.addEventListener("unhandledrejection", (e) => {
  const r = e.reason as { stack?: string } | undefined;
  note("rejection", String(r?.stack ?? e.reason));
});
for (const level of ["error", "warn"] as const) {
  const original = console[level].bind(console);
  console[level] = (...args: unknown[]) => {
    note(`console.${level}`, args.map((a) => (a instanceof Error ? `${a.name}: ${a.message}` : String(a))).join(" ").slice(0, 3000));
    original(...args);
  };
}
(window as unknown as { __probeRan?: boolean }).__probeRan = true;
note("probe", {
  userAgent: navigator.userAgent,
  trustedTypes: typeof (window as unknown as { trustedTypes?: unknown }).trustedTypes,
  webAssembly: typeof WebAssembly,
  origin: location.origin,
});
