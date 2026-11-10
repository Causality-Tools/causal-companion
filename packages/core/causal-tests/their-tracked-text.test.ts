// Causal Companion (ADR 0087, S090): another party's tracked text is not editable. A host that names the
// person's own authors (`contentLockPolicy.ownTrackedAuthors`) has every edit that would change the text of
// anyone else's tracked insertion or deletion refused, with why and a `theirTrackedText` event, whichever way
// the edit came; beside their text, and in a document's own text, the person edits as before. Run on the app's
// spike fixture, `samples/docx/editor-spike/structured-marked.docx`, whose "Requirements" section holds the
// other side's tracked replacement of a heading. This file is ours.
import { GlobalRegistrator } from '@happy-dom/global-registrator';
if (!GlobalRegistrator.isRegistered) GlobalRegistrator.register();

import assert from 'node:assert/strict';
import { existsSync, readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { describe, test } from 'node:test';
import { strFromU8, unzipSync } from 'fflate';
import { createDocxEditor, type DocxEditorInstance } from '../src/editor/docx-editor.ts';
import type { ContentLockPolicy } from '../src/store/package/ooxml-edit.ts';
import { THEIR_TRACKED_TEXT_REASON } from '../src/editor/their-tracked-text.ts';

// The app's build names its samples (`scripts/editor-build.mjs --check`), and then the file must be there; run
// from the fork inside the app's repository it is found two folders up; in the fork alone these tests are skipped.
const named = process.env.CC_EDITOR_FIXTURES;
const fixtures = named ?? resolve(process.cwd(), '../../samples/docx/editor-spike');
const MARKED = join(fixtures, 'structured-marked.docx');
if (named && !existsSync(MARKED)) throw new Error(`${MARKED} is not there`);
const skip = existsSync(MARKED) ? false : 'the app\'s samples are not beside this fork';

const THEIRS = 'Other Side (invented)';
const DELETED = 'Security';
const INSERTED = 'This paragraph is replaced by the other side, as a tracked change.';
const OWN_TEXT = 'Answer every requirement in order.';

type Opened = { editor: DocxEditorInstance; said: () => number; text: () => string };

function withMarked(policy: ContentLockPolicy | undefined, fn: (o: Opened) => void | Promise<void>, bytes?: Uint8Array) {
  const container = document.createElement('div');
  document.body.append(container);
  const editor = createDocxEditor({
    container,
    document: bytes ?? new Uint8Array(readFileSync(MARKED)),
    author: 'You',
    mode: 'edit',
    ...(policy ? { contentLockPolicy: policy } : {}),
  });
  if (!editor.surface) throw new Error('the surface did not mount');
  let count = 0;
  editor.on('theirTrackedText', () => (count += 1));
  const done = () => {
    editor.destroy();
    container.remove();
  };
  let result: void | Promise<void>;
  try {
    result = fn({ editor, said: () => count, text: () => editor.surface!.session.bodyText() });
  } catch (e) {
    done();
    throw e;
  }
  return result instanceof Promise ? result.finally(done) : done();
}

const OURS: ContentLockPolicy = { ownTrackedAuthors: ['You'] };

/** Selects `words`, and gives the paragraph and the offsets they run between. */
function select(editor: DocxEditorInstance, words: string) {
  const match = editor.findMatches(words, { matchCase: true })[0];
  assert.ok(match, `"${words}" is in the document`);
  assert.equal(editor.selectMatch(match).ok, true);
  const { anchor, head } = editor.surface!.state().selection;
  return { paragraphId: head.paragraphId, start: Math.min(anchor.offset, head.offset), end: Math.max(anchor.offset, head.offset) };
}

function caret(editor: DocxEditorInstance, paragraphId: string, offset: number) {
  const at = { paragraphId, offset };
  assert.equal(editor.exec({ type: 'setSelection', range: { anchor: at, head: at } }).ok, true);
}

/** The caret in the middle of `words`. */
function caretIn(editor: DocxEditorInstance, words: string) {
  const { paragraphId, start } = select(editor, words);
  caret(editor, paragraphId, start + 3);
}

/** Their tracked changes as the saved file holds them: `ins|del`, author, text. */
async function theirsSaved(editor: DocxEditorInstance): Promise<string[]> {
  const saved = await editor.save();
  const xml = strFromU8(unzipSync(new Uint8Array(saved as ArrayBuffer))['word/document.xml']!);
  return [...xml.matchAll(/<w:(ins|del) [^>]*w:author="([^"]*)"[^>]*>(.*?)<\/w:\1>/g)].map(
    (m) => `${m[1]}|${m[2]}|${[...m[3]!.matchAll(/<w:(?:t|delText)[^>]*>([^<]*)</g)].map((t) => t[1]).join('')}`
  );
}
const AS_SENT = [`del|${THEIRS}|${DELETED}`, `ins|${THEIRS}|${INSERTED}`];

const refused = (r: { ok: boolean; code?: string; reason?: string }, what: string) => {
  assert.equal(r.ok, false, `${what} is refused`);
  assert.equal(r.code, 'locked', what);
  assert.equal(r.reason, THEIR_TRACKED_TEXT_REASON, what);
};

describe("another party's tracked text, in the spike's marked document", { skip }, () => {
  test('typing, pasting, cutting and deleting inside their insertion are refused, each said once', async () => {
    await withMarked(OURS, async ({ editor, said, text }) => {
      const before = text();
      assert.ok(before.includes(DELETED + INSERTED), 'their deletion and their insertion are in the paragraph');

      caretIn(editor, 'replaced by the other side');
      refused(editor.can({ type: 'insertText', text: 'x' }), 'can type');
      assert.equal(said(), 0, 'asking says nothing');
      refused(editor.exec({ type: 'insertText', text: 'x' }), 'typing by command');
      assert.equal(said(), 1);
      refused(editor.exec({ type: 'pasteWithoutFormatting', text: 'pasted' }), 'a plain paste');
      refused(editor.exec({ type: 'paste', text: 'pasted', html: '<p><b>pasted</b></p>' }), 'a formatted paste');
      assert.equal(said(), 3);

      select(editor, 'replaced by the other side');
      refused(editor.can({ type: 'deleteText' }), 'can delete');
      refused(editor.exec({ type: 'deleteText' }), 'deleting a selection');
      refused(editor.exec({ type: 'cut' }), 'cutting');
      refused(editor.exec({ type: 'insertText', text: 'typed over' }), 'typing over a selection');
      assert.equal(said(), 6, 'one event for each refused edit');

      assert.equal(text(), before, 'nothing was written');
      assert.equal(editor.snapshot().canUndo, false, 'and nothing to undo');
      assert.deepEqual(await theirsSaved(editor), AS_SENT, 'the saved file holds their changes as they sent them');
    });
  });

  test('the keyboard is refused as a command is: a key, Backspace, Delete, Enter', () => {
    withMarked(OURS, ({ editor, said, text }) => {
      const before = text();
      const surface = editor.surface!;
      const keys: [string, () => void][] = [
        ['a key', () => (surface.type('k'), surface.flushPendingInput())],
        ['Backspace', () => surface.deleteBackward()],
        ['Delete', () => surface.deleteForward()],
        ['Enter', () => surface.splitParagraph()],
        ['a word deleted', () => surface.deleteWordBackward()],
      ];
      keys.forEach(([what, press], i) => {
        caretIn(editor, 'replaced by the other side');
        press();
        assert.equal(text(), before, `${what} writes nothing`);
        assert.equal(said(), i + 1, `${what} is said`);
        assert.equal(editor.snapshot().lastRejection, THEIR_TRACKED_TEXT_REASON, `${what} says why`);
      });
    });
  });

  test('a selection that reaches into their text from the person\'s own is refused whole', async () => {
    await withMarked(OURS, async ({ editor, said, text }) => {
      const before = text();
      const own = select(editor, 'Requirements');
      const theirs = select(editor, 'replaced by the other side');
      // From the heading above, across the paragraph mark, into the middle of their insertion.
      const range = { anchor: { paragraphId: own.paragraphId, offset: own.start + 4 }, head: { paragraphId: theirs.paragraphId, offset: theirs.end } };
      assert.equal(editor.exec({ type: 'setSelection', range }).ok, true);
      refused(editor.exec({ type: 'deleteText' }), 'the delete');
      editor.surface!.type('over');
      editor.surface!.flushPendingInput();
      assert.equal(text(), before, 'their text and the person\'s are both as they were');
      assert.equal(said(), 2);
      // Their deletion is hidden text the person cannot see: a selection over it is refused too.
      const start = { paragraphId: theirs.paragraphId, offset: 0 };
      const end = { paragraphId: theirs.paragraphId, offset: DELETED.length };
      assert.equal(editor.exec({ type: 'setSelection', range: { anchor: start, head: end } }).ok, true);
      refused(editor.exec({ type: 'deleteText' }), 'deleting their deletion');
      assert.deepEqual(await theirsSaved(editor), AS_SENT);
    });
  });

  test('outside their text the person types, pastes and deletes, and undoes it', async () => {
    await withMarked(OURS, async ({ editor, said, text }) => {
      const before = text();
      caretIn(editor, OWN_TEXT);
      assert.equal(editor.can({ type: 'insertText', text: 'x' }).ok, true);
      assert.deepEqual(editor.exec({ type: 'insertText', text: 'typed ' }), { ok: true, changed: true });
      assert.deepEqual(editor.exec({ type: 'pasteWithoutFormatting', text: 'pasted ' }), { ok: true, changed: true });
      select(editor, 'requirement');
      assert.deepEqual(editor.exec({ type: 'deleteText' }), { ok: true, changed: true });
      assert.ok(text().includes('Anstyped pasted wer every  in order.'), text());

      // Beside their change, in the same paragraph: before their deletion the text is the person's own.
      const theirs = select(editor, 'replaced by the other side');
      caret(editor, theirs.paragraphId, 0);
      assert.deepEqual(editor.exec({ type: 'insertText', text: 'Mine: ' }), { ok: true, changed: true });
      assert.ok(text().includes(`Mine: ${DELETED}${INSERTED}`), 'beside their change, not in it');
      // Formatting their words changes no text of theirs.
      select(editor, 'replaced by the other side');
      assert.equal(editor.exec({ type: 'toggleMark', mark: 'bold' }).ok, true, 'bold over their words');

      assert.equal(said(), 0, 'nothing was refused');
      assert.deepEqual(await theirsSaved(editor), AS_SENT, 'their changes are saved as they sent them');
      while (editor.snapshot().canUndo) assert.equal(editor.exec({ type: 'undo' }).ok, true);
      assert.equal(text(), before, 'every edit undone');
    });
  });

  test('without the host naming its authors the editor writes into their change, as upstream', async () => {
    await withMarked(undefined, async ({ editor, said }) => {
      caretIn(editor, 'replaced by the other side');
      assert.deepEqual(editor.exec({ type: 'insertText', text: 'x' }), { ok: true, changed: true });
      assert.equal(said(), 0);
      const saved = await theirsSaved(editor);
      assert.notDeepEqual(saved, AS_SENT, 'which is what the option stops');
      assert.ok(saved.some((c) => c.startsWith(`ins|${THEIRS}|`) && c.includes('x')), 'under their name');
    });
  });

  test('a tracked change by an author the host names is the person\'s own to edit', () => {
    withMarked({ ownTrackedAuthors: ['You', THEIRS] }, ({ editor, said, text }) => {
      caretIn(editor, 'replaced by the other side');
      assert.deepEqual(editor.exec({ type: 'insertText', text: 'x' }), { ok: true, changed: true });
      assert.ok(text().includes('repxlaced'), 'written');
      assert.equal(said(), 0);
    });
    // An empty list names nobody: every tracked change is someone else's.
    withMarked({ ownTrackedAuthors: [] }, ({ editor, said }) => {
      caretIn(editor, 'replaced by the other side');
      refused(editor.exec({ type: 'insertText', text: 'x' }), 'typing');
      assert.equal(said(), 1);
    });
  });
});
