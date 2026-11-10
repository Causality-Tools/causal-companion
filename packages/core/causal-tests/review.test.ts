// Causal Companion (ADR 0087, S178): another party's tracked changes reviewed in our own editor. Our review
// module switches the open core's review engine on; each change of theirs is listed, accepted or rejected one
// by one under the app's lock on their tracked text (S090); in suggesting mode an edit inside their change is
// written beside it as a change of the person's own, never into theirs; and a change the editor cannot decide
// is refused with why. Run on an invented returned document (`review-fixture.ts`). This file is ours.
import { GlobalRegistrator } from '@happy-dom/global-registrator';
if (!GlobalRegistrator.isRegistered) GlobalRegistrator.register();

import assert from 'node:assert/strict';
import { describe, test } from 'node:test';
import { createDocxEditor, type DocxEditorInstance } from '../src/editor/docx-editor.ts';
import { createCausalReviewModule } from '../src/causal/review-module.ts';
import { THEIR_TRACKED_TEXT_REASON } from '../src/editor/their-tracked-text.ts';
import { AUTHORLESS, COMMENT, LOCKED, NESTED, RETURNED, THEM, THIRD, docx, trackedIn } from './review-fixture.ts';

type Opened = { editor: DocxEditorInstance; said: () => number; text: () => string };

/** The document opened as the app opens it: the person is "You", and tracked text by anyone else is kept. */
async function withReturned(
  fn: (o: Opened) => void | Promise<void>,
  { body = RETURNED, review = true }: { body?: string; review?: boolean } = {}
) {
  const container = document.createElement('div');
  document.body.append(container);
  const editor = createDocxEditor({
    container,
    document: docx(body),
    author: 'You',
    mode: 'edit',
    contentLockPolicy: { ownTrackedAuthors: ['You'] },
    ...(review ? { modules: [createCausalReviewModule()] } : {}),
  });
  if (!editor.surface) throw new Error('the surface did not mount');
  let count = 0;
  editor.on('theirTrackedText', () => (count += 1));
  try {
    await fn({ editor, said: () => count, text: () => editor.surface!.session.bodyText() });
  } finally {
    editor.destroy();
    container.remove();
  }
}

/** Each card as the margin shows it: who, what, its words. */
const cards = (editor: DocxEditorInstance) =>
  editor.getReviewItems({ placement: false }).map((item) =>
    item.kind === 'revision'
      ? `${item.author}|${item.revisionKind}|${item.replacedText ? `${item.replacedText}>` : ''}${item.text}`
      : `${item.author}|${item.kind}|${item.text}`
  );
const keyOf = (editor: DocxEditorInstance, words: string) => {
  const item = editor.getReviewItems({ placement: false }).find((i) => i.kind === 'revision' && i.text === words);
  assert.ok(item, `a change holding "${words}" is listed`);
  return item.key;
};

/** The caret `by` characters into `words`. */
function caretIn(editor: DocxEditorInstance, words: string, by = 3) {
  select(editor, words);
  const { anchor, head } = editor.surface!.state().selection;
  const at = { paragraphId: head.paragraphId, offset: Math.min(anchor.offset, head.offset) + by };
  assert.equal(editor.exec({ type: 'setSelection', range: { anchor: at, head: at } }).ok, true);
}
function select(editor: DocxEditorInstance, words: string) {
  const match = editor.findMatches(words, { matchCase: true })[0];
  assert.ok(match, `"${words}" is in the document`);
  assert.equal(editor.selectMatch(match).ok, true);
}

const AS_SENT = [`del|${THEM}|thirty`, `ins|${THEM}|sixty working`, `ins|${THEM}|only after acceptance and `];

describe("another party's tracked changes, reviewed", () => {
  test('our module lists each change and comment; without it the editor reviews nothing', async () => {
    await withReturned(({ editor }) => {
      assert.deepEqual(cards(editor), [
        `${THEM}|replace|thirty>sixty working`,
        `${THEM}|insert|only after acceptance and `,
        `${THEM}|comment|${COMMENT}`,
      ]);
      // The two halves of a replacement are there to decide apart, for a host that asks.
      assert.equal(editor.getReviewItems({ placement: false, pairReplacements: false }).length, 4);
      assert.equal(editor.setEditingMode('suggesting').ok, true);
      assert.equal(editor.getEditingMode(), 'suggesting');
    });
    await withReturned(
      ({ editor }) => {
        assert.deepEqual(cards(editor), []);
        const refused = editor.setEditingMode('suggesting');
        assert.equal(refused.ok, false, 'no review module, no suggesting');
        assert.equal(editor.getEditingMode(), 'editing');
      },
      { review: false }
    );
  });

  test("each of their changes is accepted or rejected, one by one, under the app's lock", async () => {
    await withReturned(async ({ editor, said, text }) => {
      assert.deepEqual(trackedIn(await editor.save()), AS_SENT);
      // Their replacement, accepted: their words stand, as plain text.
      assert.deepEqual(editor.acceptReviewItem(keyOf(editor, 'sixty working')), { ok: true, changed: true });
      assert.ok(text().includes('delivers within sixty working days.'));
      assert.deepEqual(cards(editor), [`${THEM}|insert|only after acceptance and `, `${THEM}|comment|${COMMENT}`]);
      // Their insertion, rejected: it is gone.
      assert.deepEqual(editor.rejectReviewItem(keyOf(editor, 'only after acceptance and ')), { ok: true, changed: true });
      assert.ok(text().includes('Payment is due on invoice.'));
      assert.deepEqual(cards(editor), [`${THEM}|comment|${COMMENT}`]);
      assert.deepEqual(trackedIn(await editor.save()), [], 'no tracked change is left in the saved file');
      assert.equal(said(), 0, 'a decision is not an edit in their text');
      // Each decision is one undo step.
      assert.equal(editor.exec({ type: 'undo' }).ok, true);
      assert.equal(editor.exec({ type: 'undo' }).ok, true);
      assert.deepEqual(trackedIn(await editor.save()), AS_SENT);
      // And one redo step: the first decision again.
      assert.equal(editor.exec({ type: 'redo' }).ok, true);
      assert.deepEqual(trackedIn(await editor.save()), [`ins|${THEM}|only after acceptance and `]);
    });
    // The other way round: the replacement rejected, the insertion accepted.
    await withReturned(async ({ editor, text }) => {
      assert.equal(editor.rejectReviewItem(keyOf(editor, 'sixty working')).ok, true);
      assert.equal(editor.acceptReviewItem(keyOf(editor, 'only after acceptance and ')).ok, true);
      assert.ok(text().includes('delivers within thirty days.'));
      assert.ok(text().includes('Payment is due only after acceptance and on invoice.'));
      assert.deepEqual(trackedIn(await editor.save()), []);
    });
  });

  test("in suggesting mode an edit inside their insertion is the person's own change, beside theirs", async () => {
    await withReturned(async ({ editor, said }) => {
      // In editing mode the edit would go into their change, so it is refused (S090).
      caretIn(editor, 'after acceptance');
      const refused = editor.exec({ type: 'insertText', text: 'x' });
      assert.equal(refused.ok, false);
      assert.equal(!refused.ok && refused.reason, THEIR_TRACKED_TEXT_REASON);
      assert.equal(said(), 1);

      assert.equal(editor.setEditingMode('suggesting').ok, true);
      caretIn(editor, 'after acceptance');
      assert.equal(editor.can({ type: 'insertText', text: 'x' }).ok, true);
      assert.deepEqual(editor.exec({ type: 'insertText', text: 'first ' }), { ok: true, changed: true });
      // Typed by key and pasted, the same.
      caretIn(editor, 'sixty working', 6);
      editor.surface!.type('k');
      editor.surface!.flushPendingInput();
      caretIn(editor, 'working', 2);
      assert.equal(editor.exec({ type: 'pasteWithoutFormatting', text: 'pasted' }).ok, true);
      // Deleting their words is the person's proposal, kept inside their change until it is decided.
      select(editor, 'acceptance');
      assert.deepEqual(editor.exec({ type: 'deleteText' }), { ok: true, changed: true });
      assert.equal(said(), 1, 'none of it was refused');

      assert.deepEqual(trackedIn(await editor.save()), [
        `del|${THEM}|thirty`,
        `ins|${THEM}|sixty `,
        'ins|You|k',
        `ins|${THEM}|wo`,
        'ins|You|pasted',
        `ins|${THEM}|rking`,
        `ins|${THEM}|only aft`,
        'ins|You|first ',
        `ins|${THEM}|er [del|You|acceptance] and `,
      ]);
      const theirs = cards(editor).filter((c) => c.startsWith(THEM) && !c.includes('comment'));
      assert.equal(
        theirs.map((c) => c.split('|')[2]!.replace('thirty>', '')).join(''),
        'sixty workingonly after acceptance and ',
        'their words are theirs still, letter for letter'
      );
      assert.deepEqual(
        cards(editor).filter((c) => c.startsWith('You')),
        ['You|insert|k', 'You|insert|pasted', 'You|insert|first ', 'You|delete|acceptance']
      );
    });
  });

  test('what would change their words is still refused: Enter inside their change, and a decision that takes their letters', async () => {
    await withReturned(async ({ editor, said, text }) => {
      assert.equal(editor.setEditingMode('suggesting').ok, true);
      const before = text();
      caretIn(editor, 'after acceptance');
      editor.surface!.splitParagraph();
      assert.equal(text(), before, 'Enter writes nothing');
      assert.equal(said(), 1);
      assert.equal(editor.snapshot().lastRejection, THEIR_TRACKED_TEXT_REASON);

      // The person strikes a word of theirs, then accepts their own strike while their change is pending.
      select(editor, 'acceptance');
      assert.equal(editor.exec({ type: 'deleteText' }).ok, true);
      const mine = keyOf(editor, 'acceptance');
      const early = editor.acceptReviewItem(mine);
      assert.equal(early.ok, false, 'it would take letters out of their change');
      assert.equal(!early.ok && early.reason, THEIR_TRACKED_TEXT_REASON);
      assert.ok(trackedIn(await editor.save()).includes(`ins|${THEM}|only after [del|You|acceptance] and `));
      // Once their change is decided, the strike is the person's to accept.
      assert.equal(editor.acceptReviewItem(keyOf(editor, 'only after acceptance and ')).ok, true);
      assert.equal(editor.acceptReviewItem(keyOf(editor, 'acceptance')).ok, true);
      assert.ok(text().includes('Payment is due only after  and on invoice.'));
    });
  });

  test("the person's own strike of their words is not accepted while their change is pending: at its start, at its end, the whole of it", async () => {
    const whole = 'only after acceptance and ';
    for (const [struck, saved] of [
      ['only ', `ins|${THEM}|[del|You|only ]after acceptance and `],
      ['and ', `ins|${THEM}|only after acceptance [del|You|and ]`],
      [whole, `ins|${THEM}|[del|You|${whole}]`],
    ] as const) {
      await withReturned(async ({ editor, text }) => {
        assert.equal(editor.setEditingMode('suggesting').ok, true);
        select(editor, struck);
        assert.deepEqual(editor.exec({ type: 'deleteText' }), { ok: true, changed: true });
        const held = async () => trackedIn(await editor.save()).filter((c) => c.includes('acceptance')).join('');
        assert.equal(await held(), saved, `"${struck}" struck is the person's strike inside their change`);
        const strike = () => {
          const item = editor
            .getReviewItems({ placement: false })
            .find((i) => i.kind === 'revision' && i.author === 'You' && i.text === struck);
          assert.ok(item, `the person's strike of "${struck}" is listed`);
          return item.key;
        };
        const early = editor.acceptReviewItem(strike());
        assert.equal(early.ok, false, `accepting the strike of "${struck}" would take their letters`);
        assert.equal(!early.ok && early.reason, THEIR_TRACKED_TEXT_REASON);
        assert.equal(await held(), saved, 'nothing was written');
        // Taking the strike back is the person's to do: their words are as they wrote them.
        assert.deepEqual(editor.rejectReviewItem(strike()), { ok: true, changed: true });
        assert.equal(await held(), `ins|${THEM}|${whole}`);
        // Struck again, their change decided first, then the strike: the words go.
        select(editor, struck);
        assert.equal(editor.exec({ type: 'deleteText' }).ok, true);
        const theirs = editor
          .getReviewItems({ placement: false })
          .filter((i) => i.kind === 'revision' && i.author === THEM && whole.includes(i.text) && i.text.length > 0);
        assert.ok(theirs.length > 0, 'their change is listed still');
        for (const piece of theirs) assert.equal(editor.acceptReviewItem(piece.key).ok, true);
        assert.deepEqual(editor.acceptReviewItem(strike()), { ok: true, changed: true });
        assert.ok(text().includes(`Payment is due ${whole.replace(struck, '')}on invoice.`));
        assert.equal(await held(), '');
      });
    }
  });

  test("a decision on one author's change changes nobody else's: a third author's strike inside their insertion", async () => {
    const asSent = [`ins|${THEM}|to be [del|${THIRD}|fully ]reviewed and `];
    const nested = async (editor: DocxEditorInstance) => trackedIn(await editor.save()).filter((c) => /fully|reviewed/.test(c));
    const third = (editor: DocxEditorInstance) => {
      const item = editor.getReviewItems({ placement: false }).find((i) => i.kind === 'revision' && i.author === THIRD);
      assert.ok(item, "the third author's strike is listed");
      return item.key;
    };
    const theirs = (editor: DocxEditorInstance) =>
      editor.getReviewItems({ placement: false }).filter((i) => i.kind === 'revision' && i.author === THEM && !i.text.includes('sixty') && !i.text.includes('only'));
    // Accepted while their insertion is pending, the strike would take a word out of it: refused. Their
    // insertion accepted first, the strike stands alone and is decided.
    await withReturned(
      async ({ editor, text }) => {
        assert.deepEqual(await nested(editor), asSent);
        const early = editor.acceptReviewItem(third(editor));
        assert.equal(early.ok, false);
        assert.equal(!early.ok && early.reason, THEIR_TRACKED_TEXT_REASON);
        assert.deepEqual(await nested(editor), asSent, 'nothing was written');
        for (const piece of theirs(editor)) assert.equal(editor.acceptReviewItem(piece.key).ok, true);
        assert.deepEqual(await nested(editor), [`del|${THIRD}|fully `]);
        assert.equal(editor.acceptReviewItem(third(editor)).ok, true);
        assert.ok(text().includes('Each report is to be reviewed and filed.'));
        assert.deepEqual(await nested(editor), []);
      },
      { body: RETURNED + NESTED }
    );
    // The strike rejected leaves their insertion whole; their insertion rejected takes the strike with it.
    await withReturned(
      async ({ editor }) => {
        assert.equal(editor.rejectReviewItem(third(editor)).ok, true);
        assert.deepEqual(await nested(editor), [`ins|${THEM}|to be fully reviewed and `]);
      },
      { body: RETURNED + NESTED }
    );
    await withReturned(
      async ({ editor, text }) => {
        for (const piece of theirs(editor)) assert.equal(editor.rejectReviewItem(piece.key).ok, true);
        assert.ok(text().includes('Each report is filed.'));
        assert.deepEqual(await nested(editor), []);
      },
      { body: RETURNED + NESTED }
    );
  });

  test('a change the editor cannot decide is refused with why: one gone, one with no author, one in a locked control', async () => {
    await withReturned(
      async ({ editor, text }) => {
        const before = text();
        // Decided already: the card a host still shows is stale.
        const key = keyOf(editor, 'sixty working');
        assert.equal(editor.acceptReviewItem(key).ok, true);
        const stale = editor.rejectReviewItem(key);
        assert.equal(stale.ok, false);
        assert.equal(!stale.ok && stale.code, 'notFound');
        assert.equal(editor.exec({ type: 'undo' }).ok, true);

        const authorless = editor.getReviewItems({ placement: false }).find((i) => i.text === 'by courier ');
        assert.ok(authorless, 'the change with no author is listed');
        assert.equal(authorless.readOnly, true, 'and marked as one the editor cannot decide');
        for (const decide of [editor.acceptReviewItem, editor.rejectReviewItem]) {
          const refused = decide(authorless.key);
          assert.equal(refused.ok, false);
          assert.equal(!refused.ok && refused.code, 'unsupported');
          assert.ok(!refused.ok && refused.reason.length > 0, 'with why');
        }

        // The control's lock keeps what it holds, so their insertion cannot be taken out of it.
        const locked = editor.rejectReviewItem(keyOf(editor, 'fixed and '));
        assert.equal(locked.ok, false);
        assert.equal(!locked.ok && locked.code, 'locked');
        assert.ok(!locked.ok && locked.reason.length > 0, 'with why');

        assert.equal(text(), before, 'nothing was written');
        assert.deepEqual(trackedIn(await editor.save()), [
          `del|${THEM}|thirty`,
          `ins|${THEM}|sixty working`,
          `ins|${THEM}|only after acceptance and `,
          `ins|${THEM}|fixed and `,
        ]);
      },
      { body: RETURNED + AUTHORLESS + LOCKED }
    );
  });
});
