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

// S180: a paste that carried formatting but came in as plain text says why, so the host can tell the person.
test('a formatted paste that comes in plain says why, and a plain one asked for says nothing', async () => {
  const { strToU8, zipSync } = await import('fflate');
  const { createDocxEditor } = await import('../src/editor/docx-editor.ts');
  const W = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main';
  const docx = zipSync({
    '[Content_Types].xml': strToU8(
      '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>'
    ),
    '_rels/.rels': strToU8(
      '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>'
    ),
    'word/document.xml': strToU8(`<w:document xmlns:w="${W}"><w:body><w:p><w:r><w:t>Draft.</w:t></w:r></w:p></w:body></w:document>`),
  });
  const container = document.createElement('div');
  document.body.append(container);
  const editor = createDocxEditor({ container, document: docx });
  try {
    const said: string[] = [];
    editor.on('pastedPlain', (e) => said.push(e.reason));
    const huge = `<p>${'x'.repeat(5 * 1024 * 1024)}</p>`;
    assert.equal(editor.exec({ type: 'paste', text: 'Plain words.', html: huge }).ok, true);
    assert.deepEqual(said, ['too-large'], 'a formatted copy too large to read is said');
    assert.equal(editor.exec({ type: 'pasteWithoutFormatting', text: 'Asked plain.' }).ok, true);
    assert.equal(editor.exec({ type: 'paste', text: 'No formatting.' }).ok, true);
    assert.deepEqual(said, ['too-large'], 'a paste asked plain, or with no formatting, says nothing');
  } finally {
    editor.destroy();
    container.remove();
  }
});
