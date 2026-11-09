// Causal Companion (ADR 0087, S177): a paste's HTML goes through one named Trusted Types policy, so a window
// that requires Trusted Types still reads a person's formatted paste. This file is ours.
import { GlobalRegistrator } from '@happy-dom/global-registrator';
if (!GlobalRegistrator.isRegistered) GlobalRegistrator.register();

import assert from 'node:assert/strict';
import { test } from 'node:test';

test('the paste policy is made once, by its name, and passes the HTML through it', async () => {
  const made: string[] = [];
  const passed: string[] = [];
  (globalThis as { trustedTypes?: unknown }).trustedTypes = {
    createPolicy(name: string, rules: { createHTML: (s: string) => string }) {
      made.push(name);
      return { createHTML: (s: string) => (passed.push(s), { trusted: rules.createHTML(s) }) };
    },
  };
  const { parsableHtml, PASTE_POLICY } = await import('../src/editor/trusted-html.ts');
  const out = parsableHtml('<p><b>Bold</b></p>') as unknown as { trusted: string };
  parsableHtml('<p>Again</p>');
  assert.equal(PASTE_POLICY, 'docx-editor-paste');
  assert.deepEqual(made, ['docx-editor-paste'], 'one policy, made once');
  assert.deepEqual(passed, ['<p><b>Bold</b></p>', '<p>Again</p>']);
  assert.equal(out.trusted, '<p><b>Bold</b></p>', 'unchanged');
});
