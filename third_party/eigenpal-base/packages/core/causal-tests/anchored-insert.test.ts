// Causal Companion (ADR 0087, S176): an answer put in at the cursor with each claim in a bookmark is one gesture,
// so one Undo takes the answer and its anchors out and one Redo puts both back. The app's anchors are hidden
// bookmarks (`_cc_<n>`), named by the host directly; a person still cannot start a bookmark's name with an
// underscore. This file is ours.
import { GlobalRegistrator } from '@happy-dom/global-registrator';
if (!GlobalRegistrator.isRegistered) GlobalRegistrator.register();

import assert from 'node:assert/strict';
import { describe, test } from 'node:test';
import { strToU8, zipSync } from 'fflate';
import { createDocxEditor, type DocxEditorInstance } from '../src/editor/docx-editor.ts';
import { bookmarkDialogNameState } from '../src/editor/bookmark-dialog-model.ts';

const W = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main';
const CT = 'http://schemas.openxmlformats.org/package/2006/content-types';
const REL = 'http://schemas.openxmlformats.org/package/2006/relationships';
const OD = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument';
const STYLE_REL = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles';
const STYLES =
  `<w:styles xmlns:w="${W}"><w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="22"/></w:rPr></w:rPrDefault></w:docDefaults>` +
  '<w:style w:type="paragraph" w:styleId="Normal" w:default="1"><w:name w:val="Normal"/></w:style></w:styles>';

function docx(body: string): Uint8Array {
  return zipSync({
    '[Content_Types].xml': strToU8(
      `<Types xmlns="${CT}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>` +
        '<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>' +
        '<Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/></Types>'
    ),
    '_rels/.rels': strToU8(
      `<Relationships xmlns="${REL}"><Relationship Id="rId1" Type="${OD}" Target="word/document.xml"/></Relationships>`
    ),
    'word/_rels/document.xml.rels': strToU8(
      `<Relationships xmlns="${REL}"><Relationship Id="rId9" Type="${STYLE_REL}" Target="styles.xml"/></Relationships>`
    ),
    'word/styles.xml': strToU8(STYLES),
    'word/document.xml': strToU8(`<w:document xmlns:w="${W}"><w:body>${body}</w:body></w:document>`),
  });
}

const DRAFT = 'Answer every requirement in order.';
const ANSWER = '\nFirst paragraph, with claim alpha in it.\nSecond, where claim beta stands, and claim gamma.';
const CLAIMS = ['claim alpha', 'claim beta', 'claim gamma'];

function withEditor(fn: (editor: DocxEditorInstance) => void, draft = DRAFT): void {
  const container = document.createElement('div');
  document.body.append(container);
  const editor = createDocxEditor({ container, document: docx(`<w:p><w:r><w:t>${draft}</w:t></w:r></w:p>`) });
  if (!editor.surface) throw new Error('the surface did not mount');
  try {
    fn(editor);
  } finally {
    editor.destroy();
    container.remove();
  }
}

const text = (editor: DocxEditorInstance) => editor.surface!.session.bodyText();
const bookmarks = (editor: DocxEditorInstance) =>
  editor.query({ type: 'bookmarks' }).map((b) => `${b.name}${b.hidden ? ' (hidden)' : ''}`);

/** The caret at the end of the draft's one paragraph, where the person clicked. */
function caretAtEnd(editor: DocxEditorInstance): void {
  const id = editor.surface!.session.paragraphIds()[0]!;
  const at = { paragraphId: id, offset: DRAFT.length };
  assert.equal(editor.exec({ type: 'setSelection', range: { anchor: at, head: at } }).ok, true);
}

/** The answer pasted at the caret, and each claim bookmarked, all in `group`. */
function putIn(editor: DocxEditorInstance, names: string[], hidden = false, group = editor.beginHistoryGroup()) {
  const pasted = editor.exec({ type: 'pasteWithoutFormatting', text: ANSWER }, { historyGroup: group });
  const marked = CLAIMS.map((claim, i) => {
    const match = editor.findMatches(claim, { matchCase: true })[0];
    assert.ok(match, `${claim} is in the document`);
    assert.equal(editor.selectMatch(match).ok, true);
    return editor.exec({ type: 'insertBookmark', name: names[i]!, ...(hidden ? { hidden } : {}) }, { historyGroup: group });
  });
  group.end();
  return { pasted, marked };
}

describe('an answer put in at the cursor, each claim in its anchor', () => {
  test('the paste and its bookmarks are one undo step, and one redo', () => {
    withEditor((editor) => {
      caretAtEnd(editor);
      const before = text(editor);
      const { pasted, marked } = putIn(editor, ['cc_1', 'cc_2', 'cc_3']);
      assert.deepEqual(pasted, { ...pasted, ok: true, changed: true }, 'the paste joins the group');
      for (const m of marked) assert.equal(m.ok, true, `a bookmark joins the group: ${JSON.stringify(m)}`);
      const after = text(editor);
      assert.deepEqual(bookmarks(editor), ['cc_1', 'cc_2', 'cc_3']);

      assert.equal(editor.exec({ type: 'undo' }).ok, true);
      assert.equal(text(editor), before, 'one Undo takes the answer out');
      assert.deepEqual(bookmarks(editor), [], 'and its anchors');
      assert.equal(editor.snapshot().canUndo, false, 'in one step');

      assert.equal(editor.exec({ type: 'redo' }).ok, true);
      assert.equal(text(editor), after, 'one Redo puts the answer back');
      assert.deepEqual(bookmarks(editor), ['cc_1', 'cc_2', 'cc_3'], 'with its anchors');
      assert.equal(editor.snapshot().canRedo, false, 'in one step');
    });
  });
  test('the app names its anchors as hidden bookmarks, still one undo step', () => {
    withEditor((editor) => {
      caretAtEnd(editor);
      const before = text(editor);
      const { marked } = putIn(editor, ['_cc_1', '_cc_2', '_cc_3'], true);
      for (const m of marked) assert.equal(m.ok, true, JSON.stringify(m));
      assert.deepEqual(bookmarks(editor), ['_cc_1 (hidden)', '_cc_2 (hidden)', '_cc_3 (hidden)']);
      assert.equal(editor.exec({ type: 'goToBookmark', name: '_cc_2' }).ok, true);
      assert.equal(editor.query({ type: 'selectedText' }), 'claim beta', 'each anchor is round its claim');
      assert.equal(editor.exec({ type: 'undo' }).ok, true);
      assert.equal(text(editor), before);
      assert.deepEqual(bookmarks(editor), []);
      assert.equal(editor.snapshot().canUndo, false);
    });
  });

  test('a hidden name only when asked for, and never from the Bookmark dialog', () => {
    withEditor((editor) => {
      const match = editor.findMatches('requirement', { matchCase: true })[0]!;
      editor.selectMatch(match);
      const plain = editor.exec({ type: 'insertBookmark', name: '_cc_9' });
      assert.equal(plain.ok, false);
      assert.equal(!plain.ok && plain.code, 'invalidArgs', 'an underscore without hidden is refused, as before');
      const visible = editor.exec({ type: 'insertBookmark', name: 'cc_9', hidden: true });
      assert.equal(!visible.ok && visible.code, 'invalidArgs', 'hidden asks for a name starting with an underscore');
      assert.deepEqual(bookmarks(editor), [], 'neither was written');
      const dialog = bookmarkDialogNameState([], '_cc_9', true);
      assert.equal(dialog.canAdd, false, 'a person cannot add a hidden name in the dialog');
      assert.equal(dialog.problem, 'invalidStart');
    });
  });

  test('a claim is found whatever its length', () => {
    const long = `${'A claim that runs to a paragraph, '.repeat(18)}and ends here.`;
    assert.ok(long.length > 600);
    withEditor((editor) => {
      const found = editor.findMatches(long, { matchCase: true });
      assert.equal(found.length, 1, 'found whole');
      assert.equal(found[0]!.length, long.length);
      const marked = editor.setHighlights('claims', found);
      assert.deepEqual(marked, { applied: 1, unavailable: 0 });
    }, long);
  });

  test('a rich paste does not join a group, and writes nothing when refused', () => {
    withEditor((editor) => {
      caretAtEnd(editor);
      const before = text(editor);
      const group = editor.beginHistoryGroup();
      const r = editor.exec({ type: 'paste', text: 'x', html: '<p>x</p>' }, { historyGroup: group });
      assert.equal(!r.ok && r.code, 'unsupported');
      assert.equal(text(editor), before);
      const plain = editor.exec({ type: 'paste', text: ANSWER }, { historyGroup: group });
      assert.equal(plain.ok, true, 'a plain paste does');
      group.end();
    });
  });

  test('a group closed by the document being replaced refuses, and writes nothing', () => {
    withEditor((editor) => {
      caretAtEnd(editor);
      const group = editor.beginHistoryGroup();
      editor.load(docx(`<w:p><w:r><w:t>${DRAFT}</w:t></w:r></w:p>`));
      caretAtEnd(editor);
      const before = text(editor);
      const r = editor.exec({ type: 'pasteWithoutFormatting', text: ANSWER }, { historyGroup: group });
      assert.equal(r.ok, false);
      assert.match(!r.ok ? r.reason : '', /begin a new group/, 'it says why');
      assert.equal(text(editor), before, 'nothing half put in');
    });
  });
});

describe('paragraphs named by their block ids', () => {
  test('each paragraph lists the block id the outline, the matches and the selection use', () => {
    withEditor((editor) => {
      const listed = editor.query({ type: 'paragraphs' });
      const match = editor.findMatches('requirement', { matchCase: true })[0]!;
      assert.equal(listed[0]!.blockId, match.blockId, 'the same id as a match');
      assert.equal(listed[0]!.blockId, editor.surface!.session.paragraphIds()[0], 'and a semantic position');
      const at = { paragraphId: listed[0]!.blockId!, offset: 3 };
      assert.equal(editor.exec({ type: 'setSelection', range: { anchor: at, head: at } }).ok, true);
      assert.equal(editor.snapshot().selection?.from && 'paraId' in editor.snapshot().selection!.from ? editor.snapshot().selection!.from.paraId : undefined, listed[0]!.paraId, 'the selection names its paraId');
    });
  });
});
