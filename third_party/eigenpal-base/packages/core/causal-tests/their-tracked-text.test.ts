// Causal Companion (ADR 0087, S090): another party's tracked text is not editable. A host that names the
// person's own authors (`contentLockPolicy.ownTrackedAuthors`) has every edit that would change what is in
// anyone else's tracked insertion or deletion (its letters, a tab, a break, a picture) refused, with why and a
// `theirTrackedText` event, whichever way the edit came; beside their text, at either edge of it, and in a
// document's own text, the person edits as before. Run on the app's
// spike fixture, `samples/docx/editor-spike/structured-marked.docx`, whose "Requirements" section holds the
// other side's tracked replacement of a heading. This file is ours.
import { GlobalRegistrator } from '@happy-dom/global-registrator';
if (!GlobalRegistrator.isRegistered) GlobalRegistrator.register();

import assert from 'node:assert/strict';
import { existsSync, readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { describe, test } from 'node:test';
import { strFromU8, strToU8, unzipSync, zipSync } from 'fflate';
import { createDocxEditor, type DocxEditorInstance } from '../src/editor/docx-editor.ts';
import type { ContentLockPolicy } from '../src/store/package/ooxml-edit.ts';
import { THEIR_TRACKED_TEXT_REASON } from '../src/editor/their-tracked-text.ts';
import { readOoxmlPart } from '../src/store/package/ooxml-tree.ts';
import { theirTrackedTextKept } from '../src/store/store/their-tracked-text.ts';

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

/** What a tracked change holds, read from its XML: its letters, a tab as `\t`, a break as `\n` and its type, a picture. */
function contentOf(inner: string): string {
  const parts = inner.matchAll(/<w:(?:t|delText)(?:\s[^>]*)?>([^<]*)<|<w:(tab|br|cr|drawing)\b([^>]*)>/g);
  return [...parts]
    .map((m) => {
      if (m[2] === undefined) return m[1];
      if (m[2] === 'tab') return '\t';
      if (m[2] === 'drawing') return '[picture]';
      return /w:type="page"/.test(m[3]!) ? '\n(page)' : '\n';
    })
    .join('');
}

/** Their tracked changes as the saved file holds them: `ins|del`, author, what is in it. */
async function theirsSaved(editor: DocxEditorInstance): Promise<string[]> {
  const xml = await savedXml(editor);
  return [...xml.matchAll(/<w:(ins|del) [^>]*w:author="([^"]*)"[^>]*>(.*?)<\/w:\1>/g)].map(
    (m) => `${m[1]}|${m[2]}|${contentOf(m[3]!)}`
  );
}
async function savedXml(editor: DocxEditorInstance): Promise<string> {
  const saved = await editor.save();
  return strFromU8(unzipSync(new Uint8Array(saved as ArrayBuffer))['word/document.xml']!);
}
const AS_SENT = [`del|${THEIRS}|${DELETED}`, `ins|${THEIRS}|${INSERTED}`];

// The marked document with a tab and a line break of theirs inside their insertion.
const WITH_ATOMS = `ins|${THEIRS}|This paragraph is \treplaced by the other side,\n as a tracked change.`;
function markedWithAtoms(): Uint8Array {
  const files = unzipSync(new Uint8Array(readFileSync(MARKED)));
  const xml = strFromU8(files['word/document.xml']!);
  const t = '<w:t xml:space="preserve">';
  const changed = xml.replace(
    `${t}${INSERTED}</w:t>`,
    `${t}This paragraph is </w:t><w:tab/>${t}replaced by the other side,</w:t><w:br/>${t} as a tracked change.</w:t>`
  );
  assert.notEqual(changed, xml, 'their insertion is where the fixture has it');
  return zipSync({ ...files, 'word/document.xml': strToU8(changed) });
}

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

      // A break is no letter, and is theirs to put in all the same.
      caretIn(editor, 'replaced by the other side');
      refused(editor.can({ type: 'insertBreak', kind: 'line' }), 'can break the line');
      refused(editor.exec({ type: 'insertBreak', kind: 'line' }), 'a line break');
      refused(editor.exec({ type: 'insertBreak', kind: 'page' }), 'a page break');
      assert.equal(said(), 8);

      assert.equal(text(), before, 'nothing was written');
      assert.equal(editor.snapshot().canUndo, false, 'and nothing to undo');
      assert.deepEqual(await theirsSaved(editor), AS_SENT, 'the saved file holds their changes as they sent them');
    });
  });

  test('the keyboard is refused as a command is: a key, Backspace, Delete, Enter, Tab, a line break, a page break', async () => {
    await withMarked(OURS, async ({ editor, said, text }) => {
      const before = text();
      const surface = editor.surface!;
      const keys: [string, () => void][] = [
        ['a key', () => (surface.type('k'), surface.flushPendingInput())],
        ['Backspace', () => surface.deleteBackward()],
        ['Delete', () => surface.deleteForward()],
        ['Enter', () => surface.splitParagraph()],
        ['a word deleted', () => surface.deleteWordBackward()],
        // What surface-input.ts calls for Tab, Shift+Enter and Ctrl or Cmd+Enter: none of them adds a letter.
        ['Tab', () => surface.insertTab()],
        ['a line break', () => surface.insertLineBreak()],
        ['a page break', () => surface.insertPageBreak()],
      ];
      keys.forEach(([what, press], i) => {
        caretIn(editor, 'replaced by the other side');
        press();
        assert.equal(text(), before, `${what} writes nothing`);
        assert.equal(said(), i + 1, `${what} is said`);
        assert.equal(editor.snapshot().lastRejection, THEIR_TRACKED_TEXT_REASON, `${what} says why`);
      });
      assert.equal(editor.snapshot().canUndo, false, 'nothing to undo');
      assert.deepEqual(await theirsSaved(editor), AS_SENT, 'the saved file holds their changes as they sent them');
    });
  });

  test('a tab and a break of theirs are kept as their letters are, and are formatted with them', async () => {
    await withMarked(
      OURS,
      async ({ editor, said, text }) => {
        const sent = [AS_SENT[0], WITH_ATOMS];
        assert.deepEqual(await theirsSaved(editor), sent, 'the tab and the break are in their insertion');
        const before = text();
        const surface = editor.surface!;
        const after = select(editor, 'replaced by the other side,');

        caret(editor, after.paragraphId, after.start);
        surface.deleteBackward();
        assert.equal(said(), 1, 'Backspace over their tab is refused');
        caret(editor, after.paragraphId, after.end);
        surface.deleteForward();
        assert.equal(said(), 2, 'Delete over their break is refused');
        // The tab and the break alone, selected: nothing of theirs is a letter here.
        const tab = { anchor: { paragraphId: after.paragraphId, offset: after.start - 1 }, head: { paragraphId: after.paragraphId, offset: after.start } };
        assert.equal(editor.exec({ type: 'setSelection', range: tab }).ok, true);
        refused(editor.exec({ type: 'deleteText' }), 'deleting their tab');
        refused(editor.exec({ type: 'insertText', text: ' ' }), 'typing over their tab');
        assert.equal(said(), 4);
        assert.equal(text(), before, 'nothing was written');
        assert.equal(editor.snapshot().canUndo, false, 'and nothing to undo');
        assert.deepEqual(await theirsSaved(editor), sent);

        // Bold over all of it: their runs are split and marked, what they hold is the same.
        const whole = select(editor, 'This paragraph is');
        const range = { anchor: { paragraphId: whole.paragraphId, offset: whole.start }, head: { paragraphId: whole.paragraphId, offset: after.end + 1 } };
        assert.equal(editor.exec({ type: 'setSelection', range }).ok, true);
        assert.deepEqual(editor.exec({ type: 'toggleMark', mark: 'bold' }), { ok: true, changed: true });
        assert.equal(said(), 4, 'formatting is not refused');
        assert.deepEqual(await theirsSaved(editor), sent, 'and their insertion holds what it held');
      },
      markedWithAtoms()
    );
  });

  test('at either edge of their insertion the person writes text of their own', async () => {
    await withMarked(OURS, async ({ editor, said, text }) => {
      const theirs = select(editor, INSERTED);
      const edits: [string, number, () => unknown][] = [
        ['typing after it', theirs.end, () => editor.exec({ type: 'insertText', text: ' Mine.' })],
        ['a tab after it', theirs.end, () => editor.surface!.insertTab()],
        ['typing before it', theirs.start, () => editor.exec({ type: 'insertText', text: 'Mine: ' })],
      ];
      for (const [what, offset, edit] of edits) {
        const before = text();
        caret(editor, theirs.paragraphId, offset);
        assert.equal(editor.can({ type: 'insertText', text: 'x' }).ok, true, `${what}: can`);
        edit();
        assert.notEqual(text(), before, `${what} is written`);
        assert.deepEqual(await theirsSaved(editor), AS_SENT, `${what} is not in their change`);
      }
      assert.equal(said(), 0, 'nothing was refused');
      const xml = await savedXml(editor);
      assert.ok(
        xml.includes('<w:r><w:t xml:space="preserve">Mine: </w:t></w:r><w:ins ') &&
          xml.includes('</w:ins><w:r><w:tab/><w:t xml:space="preserve"> Mine.</w:t></w:r>'),
        "before and after their insertion, in runs of the person's own"
      );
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
      assert.deepEqual(editor.exec({ type: 'toggleMark', mark: 'bold' }), { ok: true, changed: true }, 'bold over their words');

      assert.equal(said(), 0, 'nothing was refused');
      assert.deepEqual(await theirsSaved(editor), AS_SENT, 'their changes are saved as they sent them');
      const bold = /<w:ins [^>]*>.*?<w:r><w:rPr><w:b\/>(?:<w:bCs\/>)?<\/w:rPr><w:t[^>]*>replaced by the other side<\/w:t><\/w:r>.*?<\/w:ins>/;
      assert.match(await savedXml(editor), bold, 'and their words are bold in the saved file, inside their insertion');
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

// The store's rule itself, on parts read from XML: what counts as theirs and what does not.
describe("what another party's tracked change holds", () => {
  const W = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main';
  const part = (inner: string) => {
    const xml = `<w:document xmlns:w="${W}"><w:body><w:p><w:r><w:t>Mine </w:t></w:r><w:ins w:id="1" w:author="Them">${inner}</w:ins><w:r><w:t> mine</w:t></w:r></w:p></w:body></w:document>`;
    const read = readOoxmlPart(xml, { name: 'word/document.xml', contentType: 'application/xml' });
    assert.equal(read.ok, true, inner);
    if (!read.ok) throw new Error(read.reason);
    return read.part;
  };
  const kept = (before: string, after: string) => theirTrackedTextKept(part(before), part(after), ['You']);
  const PICTURE = '<w:r><w:drawing><wp:inline xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"/></w:drawing></w:r>';

  test('a tab, a break, a picture or a note mark added to it or taken from it changes it', () => {
    const atoms = ['<w:r><w:tab/></w:r>', '<w:r><w:br/></w:r>', '<w:r><w:br w:type="page"/></w:r>', '<w:r><w:cr/></w:r>', PICTURE, '<w:r><w:footnoteReference w:id="2"/></w:r>', '<w:r><w:sym w:font="Symbol" w:char="F0B7"/></w:r>'];
    for (const atom of atoms) {
      const plain = '<w:r><w:t>their words</w:t></w:r>';
      assert.equal(kept(plain, plain + atom), false, `added: ${atom}`);
      assert.equal(kept(plain + atom, plain), false, `taken: ${atom}`);
      assert.equal(kept(plain + atom, atom + plain), false, `moved: ${atom}`);
      assert.equal(kept(plain + atom, plain + atom), true, `as it was: ${atom}`);
    }
    assert.equal(kept('<w:r><w:br/></w:r>', '<w:r><w:br w:type="page"/></w:r>'), false, 'a line break made a page break');
  });

  test('formatting, a split run, a comment and a bookmark on it leave it as it was', () => {
    const before = '<w:r><w:t>their </w:t><w:tab/><w:t>words</w:t></w:r>';
    const same = [
      '<w:r><w:rPr><w:b/></w:rPr><w:t>their </w:t><w:tab/><w:t>words</w:t></w:r>',
      '<w:r><w:t>the</w:t></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>ir </w:t><w:tab/></w:r><w:r><w:t>words</w:t></w:r>',
      '<w:commentRangeStart w:id="7"/><w:r><w:t>their </w:t><w:tab/><w:t>words</w:t></w:r><w:commentRangeEnd w:id="7"/><w:r><w:commentReference w:id="7"/></w:r>',
      '<w:bookmarkStart w:id="8" w:name="here"/><w:r><w:t>their </w:t><w:tab/><w:t>words</w:t></w:r><w:bookmarkEnd w:id="8"/>',
    ];
    for (const after of same) assert.equal(kept(before, after), true, after);
    assert.equal(kept(before, '<w:r><w:t>their words</w:t></w:r>'), false, 'the tab gone');
    assert.equal(kept(before, '<w:r><w:t>their </w:t><w:tab/><w:t>word</w:t></w:r>'), false, 'a letter gone');
  });
});
