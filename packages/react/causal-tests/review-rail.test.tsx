// Causal Companion (ADR 0087, S178): our review rail, on the real engine with our review module. Each tracked
// change and comment of an invented returned document has a card; a change has Accept and Reject, which decide
// it in the document; a change the editor cannot decide, and a decision it refuses, say why on the card, with
// the host's way out beside it, and a refusal is told to the host. This file is ours.
import { GlobalRegistrator } from '@happy-dom/global-registrator';
if (!GlobalRegistrator.isRegistered) GlobalRegistrator.register();

import assert from 'node:assert/strict';
import { describe, test } from 'node:test';
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { createDocxEditor, type DocxEditorInstance } from '../../core/src/editor/docx-editor.ts';
import { createCausalReviewModule } from '../../core/src/causal/review-module.ts';
import { AUTHORLESS, COMMENT, LOCKED, RETURNED, THEM, docx, trackedIn } from '../../core/causal-tests/review-fixture.ts';
import {
  REVIEW_CANNOT_DECIDE,
  REVIEW_THEIRS_FIRST,
  ReviewRail,
  type ReviewRailPending,
  type ReviewRailUnresolved,
} from '../src/causal/ReviewRail.tsx';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

type Shown = {
  editor: DocxEditorInstance;
  rail: HTMLElement;
  unresolved: ReviewRailUnresolved[];
  /** Each count the host was told, as `theirs/own/comments`. */
  pending: string[];
  /** What the host was last told. */
  last: () => ReviewRailPending;
  /** Each card as it reads: its text, and its buttons after a bar. */
  cards: () => string[];
  press: (card: string, button: string) => Promise<void>;
  settle: () => Promise<void>;
};

async function withRail(body: string, fn: (s: Shown) => Promise<void>) {
  const container = document.createElement('div');
  const rail = document.createElement('div');
  document.body.append(container, rail);
  const editor = createDocxEditor({
    container,
    document: docx(body),
    author: 'You',
    mode: 'edit',
    contentLockPolicy: { ownTrackedAuthors: ['You'] },
    modules: [createCausalReviewModule()],
  });
  const unresolved: ReviewRailUnresolved[] = [];
  const pending: string[] = [];
  let last: ReviewRailPending | null = null;
  const told = (p: ReviewRailPending) => {
    last = p;
    pending.push(`${p.theirs}/${p.own}/${p.comments}`);
  };
  const root = createRoot(rail);
  const settle = () => act(async () => void (await new Promise((done) => setTimeout(done, 0))));
  await act(async () => {
    root.render(
      <ReviewRail
        editor={editor}
        own={['You']}
        onPending={told}
        onUnresolved={(u) => unresolved.push(u)}
        unresolvedAction={<button type="button">Open in Word</button>}
      />
    );
  });
  await settle();
  const items = () => [...rail.querySelectorAll('li')];
  const words = (li: Element) => {
    const said = [...li.querySelectorAll('.causal-review-author, .causal-review-what, .causal-review-text, .causal-review-unresolved p')]
      .map((n) => n.textContent!.trim())
      .join(' · ');
    const buttons = [...li.querySelectorAll('button:not(.causal-review-where)')].map((b) => b.textContent);
    return buttons.length > 0 ? `${said} | ${buttons.join(', ')}` : said;
  };
  try {
    await fn({
      editor,
      rail,
      unresolved,
      pending,
      last: () => last!,
      cards: () => items().map(words),
      settle,
      press: async (card, button) => {
        const li = items().find((i) => i.textContent!.includes(card));
        assert.ok(li, `a card holding "${card}"`);
        const b = [...li.querySelectorAll('button')].find((x) => x.textContent === button);
        assert.ok(b, `${button} on the card holding "${card}"`);
        await act(async () => b.click());
        await settle();
      },
    });
  } finally {
    await act(async () => root.unmount());
    editor.destroy();
    container.remove();
    rail.remove();
  }
}

describe('the review rail', () => {
  test('a card for each change and comment; Accept and Reject decide a change in the document', async () => {
    await withRail(RETURNED, async ({ editor, rail, cards, press, unresolved, pending }) => {
      assert.equal(rail.querySelector('ol')!.getAttribute('aria-label'), 'Changes and comments');
      assert.deepEqual(cards(), [
        `${THEM} · Replaced · thirty sixty working | Accept, Reject`,
        `${THEM} · Inserted · only after acceptance and | Accept, Reject`,
        `${THEM} · Comment · ${COMMENT}`,
      ]);
      await press('sixty working', 'Accept');
      assert.deepEqual(cards(), [
        `${THEM} · Inserted · only after acceptance and | Accept, Reject`,
        `${THEM} · Comment · ${COMMENT}`,
      ]);
      await press('only after acceptance', 'Reject');
      assert.deepEqual(cards(), [`${THEM} · Comment · ${COMMENT}`]);
      const text = editor.surface!.session.bodyText();
      assert.ok(text.includes('delivers within sixty working days.'));
      assert.ok(text.includes('Payment is due on invoice.'));
      assert.deepEqual(trackedIn(await editor.save()), []);
      assert.deepEqual(unresolved, []);
      assert.deepEqual(pending, ['2/0/1', '1/0/1', '0/0/1'], 'the host is told what is left of theirs to decide');
    });
  });

  test("the person's own change, made beside theirs, has its card under their own name, and follows the document", async () => {
    await withRail(RETURNED, async ({ editor, cards, settle, pending }) => {
      assert.equal(editor.setEditingMode('suggesting').ok, true);
      const match = editor.findMatches('on invoice', { matchCase: true })[0]!;
      assert.equal(editor.selectMatch(match).ok, true);
      await act(async () => void editor.exec({ type: 'insertText', text: 'at once' }));
      await settle();
      assert.deepEqual(cards().slice(1, 3), [
        `${THEM} · Inserted · only after acceptance and | Accept, Reject`,
        'You · Replaced · on invoice at once | Accept, Reject',
      ]);
      assert.deepEqual(pending, ['2/0/1', '2/1/1']);
    });
  });

  test("the person's own strike of their words, accepted early, says to decide theirs first; nothing is written", async () => {
    await withRail(RETURNED, async ({ editor, cards, press, settle, unresolved, last }) => {
      assert.deepEqual(last().authors, [THEM]);
      assert.equal(last().undecidable, 0);
      assert.equal(editor.setEditingMode('suggesting').ok, true);
      const match = editor.findMatches('only ', { matchCase: true })[0]!;
      assert.equal(editor.selectMatch(match).ok, true);
      await act(async () => void editor.exec({ type: 'deleteText' }));
      await settle();
      await press('You', 'Accept');
      assert.ok(
        cards().includes(`You · Deleted · only · ${REVIEW_THEIRS_FIRST} | Accept, Reject, Open in Word`),
        cards().join('\n')
      );
      assert.equal(unresolved.length, 1);
      assert.equal(unresolved[0]!.words, REVIEW_THEIRS_FIRST);
      assert.ok(
        trackedIn(await editor.save()).some((c) => c.includes('[del|You|only ]')),
        'their change holds the struck word still'
      );
      assert.equal(last().undecidable, 0, 'a decision refused for their sake leaves theirs to decide');
    });
  });

  test('a change the editor cannot decide says so, and a refused decision says why and is told to the host', async () => {
    await withRail(AUTHORLESS + LOCKED, async ({ editor, cards, press, unresolved, last }) => {
      assert.deepEqual(cards(), [
        `Unknown author · Inserted · by courier · ${REVIEW_CANNOT_DECIDE} | Open in Word`,
        `${THEM} · Inserted · fixed and | Accept, Reject`,
      ]);
      // The host is told whose they are, and that the one with no author waits for Word.
      assert.deepEqual(last(), { theirs: 2, undecidable: 1, authors: ['', THEM], own: 0, comments: 0 });
      await press('fixed and', 'Reject');
      assert.equal(last().undecidable, 2, 'the one the control kept waits for Word too, once asked');
      const [, locked] = cards();
      assert.match(locked!, /fixed and · This change is locked: .+\. \| Accept, Reject, Open in Word$/);
      assert.equal(unresolved.length, 1);
      assert.equal(unresolved[0]!.action, 'reject');
      assert.equal(unresolved[0]!.code, 'locked');
      assert.match(unresolved[0]!.words, /^This change is locked: /);
      assert.ok(editor.surface!.session.bodyText().includes('The fee is fixed and final.'), 'nothing was written');
      // Accepting keeps what the control holds, so it goes through, and the card goes with it.
      await press('fixed and', 'Accept');
      assert.deepEqual(cards(), [`Unknown author · Inserted · by courier · ${REVIEW_CANNOT_DECIDE} | Open in Word`]);
      assert.deepEqual(last(), { theirs: 1, undecidable: 1, authors: [''], own: 0, comments: 0 });
    });
  });

  test('a document with no change and no comment draws nothing', async () => {
    await withRail('<w:p><w:r><w:t>Nothing to review.</w:t></w:r></w:p>', async ({ rail, pending, last }) => {
      assert.equal(rail.innerHTML, '');
      assert.deepEqual(pending, ['0/0/0']);
      assert.deepEqual(last(), { theirs: 0, undecidable: 0, authors: [], own: 0, comments: 0 });
    });
  });
});
