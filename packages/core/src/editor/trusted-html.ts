// Causal Companion's addition to the fork (ADR 0087, S177); this file is ours.
//
// A window that requires Trusted Types for script sinks (`require-trusted-types-for 'script'`, as Causal
// Companion's does) refuses `DOMParser.parseFromString` on a plain string, so a person's paste of formatted
// text from Word or a web page fell back to plain text. The pasted HTML is parsed into an inert, detached
// document that never reaches an HTML sink (clipboard-html-read.ts walks it and emits escaped XML only), so it
// is handed over through one named policy that passes it unchanged. Without Trusted Types, or where a policy
// cannot be made, the string goes as it is, and a refused parse still falls back to plain text.

/** The policy's name, for a window's CSP `trusted-types` directive to allow. */
export const PASTE_POLICY = 'docx-editor-paste';

type Policy = { createHTML: (input: string) => unknown };
let policy: Policy | null | undefined;

/** The pasted HTML in the form `DOMParser.parseFromString` takes under the window's Trusted Types. */
export function parsableHtml(html: string): string {
  if (policy === undefined) {
    const tt = (globalThis as { trustedTypes?: { createPolicy?: (name: string, rules: object) => Policy } })
      .trustedTypes;
    try {
      policy = tt?.createPolicy ? tt.createPolicy(PASTE_POLICY, { createHTML: (input: string) => input }) : null;
    } catch {
      policy = null;
    }
  }
  // A TrustedHTML passes where the DOM's types name a string.
  return (policy ? policy.createHTML(html) : html) as string;
}
