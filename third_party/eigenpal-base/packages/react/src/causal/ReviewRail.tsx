// Causal Companion (ADR 0087, S178): our own review rail, a card for each tracked change and comment.
//
// The open core lists the review items and decides them (`getReviewItems`, `acceptReviewItem`,
// `rejectReviewItem`) once a review module is registered (`createCausalReviewModule`, ours, in the core
// package); upstream draws their cards only in its Pro package, which this fork does not hold. This is ours,
// written from the open core's contract alone: a plain list in document order, a card for each change with
// Accept and Reject and one for each comment with its replies. Choosing a card brings its text into view.
// A change the editor cannot decide says so on its card, where the host may put its own way out
// (`unresolvedAction`), and a decision the editor refuses says why and is told to the host (`onUnresolved`).
// The host is told how many changes are pending, theirs and the person's own, whose theirs are, and how many
// of theirs cannot be decided here (`onPending`), so it can put the editor in suggesting mode while a change
// by anyone else is there to be decided and edited beside, and leave it when none that can be decided is left.
// It reserves no gutter and offers no comment draft, so it may stand inside the editor or beside it, given
// the editor. This file is ours.
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import type {
  Editor,
  ExecResult,
  ReviewCommentPlacement,
  ReviewItemPlacement,
  ReviewRevisionPlacement,
} from '@docx-editor.dev/core/contracts/editor';
import { THEIR_TRACKED_TEXT_REASON } from '@docx-editor.dev/core';
import { useDocxEditor } from '../editor/context';
import { deferredNotifier } from '../editor/useEditorState';

/** A decision the editor refused, or a change it cannot decide at all. */
export interface ReviewRailUnresolved {
  /** The card's key, as `getReviewItems` gave it. */
  readonly key: string;
  readonly action: 'accept' | 'reject';
  /** Why, in the person's words. */
  readonly words: string;
  /** The editor's own code and reason, for a host that tells them apart. */
  readonly code?: string;
  readonly reason: string;
}

/** How many review items the document holds now. */
export interface ReviewRailPending {
  /** Tracked changes by anyone but the person, one with no author included. */
  readonly theirs: number;
  /**
   * How many of `theirs` cannot be decided here: one the editor cannot decide at all (one with no author),
   * and one a content control's lock or data binding kept when the person asked. They wait for Word, so a
   * host does not hold the person to deciding them.
   */
  readonly undecidable: number;
  /** Whose `theirs` are, each name once in document order; an empty name is a change with no author. */
  readonly authors: readonly string[];
  /** Tracked changes by the person's own authors. */
  readonly own: number;
  readonly comments: number;
}

export interface ReviewRailProps {
  /** The editor to review. Left out, the one the nearest `DocxEditor` provides. */
  readonly editor?: Editor | null;
  /** The person's own tracked-change authors: their cards are named `ownName`. */
  readonly own?: readonly string[];
  /** What the person's own changes are called. Default "You". */
  readonly ownName?: string;
  /**
   * Told what is pending, at first and each time it changes: tracked changes by anyone but the person
   * (`theirs`, with whose they are and how many cannot be decided here), the person's own (`own`), and comments.
   */
  readonly onPending?: (pending: ReviewRailPending) => void;
  /** Told each time a decision is refused. */
  readonly onUnresolved?: (unresolved: ReviewRailUnresolved) => void;
  /** Shown on a card whose change cannot be decided here, after why: the host's way out. */
  readonly unresolvedAction?: ReactNode;
  readonly className?: string;
  /** The list's accessible name. Default "Changes and comments". */
  readonly label?: string;
}

/** What a change did, for its card. */
export function reviewChangeWords(placement: ReviewRevisionPlacement): string {
  switch (placement.revisionKind) {
    case 'insert':
      return 'Inserted';
    case 'delete':
      return 'Deleted';
    case 'replace':
      return 'Replaced';
    case 'moveFrom':
      return 'Moved from here';
    case 'moveTo':
      return 'Moved here';
    case 'format':
      return 'Formatting changed';
    case 'paragraphMark':
      return placement.item.markDirection === 'delete' || placement.item.markDirection === 'moveFrom'
        ? 'Paragraphs joined'
        : 'Paragraph split';
    default:
      return 'Table or layout changed';
  }
}

/** Why a change cannot be decided here at all. */
export const REVIEW_CANNOT_DECIDE = 'This change cannot be accepted or rejected here.';

/** Why a decision that would change another author's pending change is refused, and what to do first. */
export const REVIEW_THEIRS_FIRST =
  "Deciding this now would change another author's tracked change that is still to decide. Accept or reject that one first.";

/** Whether a refusal is a content control's lock or data binding keeping the change as it is. */
const keptByControl = (result: Exclude<ExecResult, { ok: true }>): boolean =>
  result.reason.startsWith('locked-content:') || result.reason.startsWith('bound-content:');

/** A refused decision, in the person's words. */
export function reviewRefusalWords(result: Exclude<ExecResult, { ok: true }>): string {
  if (result.reason === THEIR_TRACKED_TEXT_REASON) return REVIEW_THEIRS_FIRST;
  switch (result.code) {
    case 'notFound':
      return 'That change is no longer in the document.';
    case 'unsupported':
      return REVIEW_CANNOT_DECIDE;
    case 'locked':
      return `This change is locked: ${result.reason}.`;
    case 'bound':
      return `This change is in content filled from data: ${result.reason}.`;
    default:
      return `The editor refused: ${result.reason}.`;
  }
}

const isReply = (placement: ReviewItemPlacement): placement is ReviewCommentPlacement =>
  placement.kind === 'comment' &&
  (placement.parentId !== undefined || placement.parentRevisionId !== undefined);

/**
 * A card for each tracked change and comment of the editor's document, in document order. Draws nothing
 * while the document holds none.
 */
export function ReviewRail(props: ReviewRailProps) {
  const provided = useDocxEditor();
  const editor = props.editor === undefined ? provided : props.editor;
  const { own, ownName = 'You', onPending, onUnresolved, unresolvedAction, className, label } = props;
  // Rises when the document or the active item changes, so the cards are read again.
  const [tick, setTick] = useState(0);
  // The last refusal of each card, said until the card's next decision or the next change.
  const [refused, setRefused] = useState<Readonly<Record<string, string>>>({});
  // The changes a content control kept when the person asked, by key, for as long as this editor is given.
  const [kept, setKept] = useState<ReadonlySet<string>>(() => new Set());

  useEffect(() => {
    setKept((was) => (was.size > 0 ? new Set() : was));
    if (!editor) return undefined;
    setTick((n) => n + 1);
    const notify = deferredNotifier(() => setTick((n) => n + 1));
    const offChange = editor.on('change', () => {
      setRefused((was) => (Object.keys(was).length > 0 ? {} : was));
      notify();
    });
    const offSelection = editor.on('selectionChange', notify);
    return () => {
      offChange();
      offSelection();
    };
  }, [editor]);

  const placements = useMemo<readonly ReviewItemPlacement[]>(() => {
    if (!editor) return [];
    try {
      // No geometry is asked for: the cards stand in a list, not at their text's height.
      return editor.getReviewItems({ placement: false });
    } catch {
      return [];
    }
    // `tick` is the read's only input besides the editor.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [editor, tick]);

  const decide = useCallback(
    (key: string, action: 'accept' | 'reject') => {
      if (!editor) return;
      const result = action === 'accept' ? editor.acceptReviewItem(key) : editor.rejectReviewItem(key);
      if (result.ok) {
        setRefused((was) => {
          if (!(key in was)) return was;
          const { [key]: _gone, ...rest } = was;
          return rest;
        });
        setTick((n) => n + 1);
        return;
      }
      const words = reviewRefusalWords(result);
      setRefused((was) => ({ ...was, [key]: words }));
      if (keptByControl(result)) setKept((was) => (was.has(key) ? was : new Set(was).add(key)));
      onUnresolved?.({
        key,
        action,
        words,
        reason: result.reason,
        ...(result.code ? { code: result.code } : {}),
      });
    },
    [editor, onUnresolved]
  );

  // Counted on each half of a replacement's own author: a pair is one change.
  const changes = placements.filter((placement) => placement.kind === 'revision');
  const notMine = changes.filter((placement) => !(own?.includes(placement.author) ?? false));
  const theirs = notMine.length;
  const mine = changes.length - theirs;
  const undecidable = notMine.filter(
    (placement) => (placement.kind === 'revision' && placement.readOnly) || kept.has(placement.key)
  ).length;
  // One string, so the host is told again only when a name comes or goes.
  const authors = [...new Set(notMine.map((placement) => placement.author))].join('\u0000');
  const comments = placements.filter((placement) => placement.kind === 'comment').length;
  const told = useRef(onPending);
  told.current = onPending;
  useEffect(() => {
    if (editor)
      told.current?.({
        theirs,
        undecidable,
        authors: theirs > 0 ? authors.split('\u0000') : [],
        own: mine,
        comments,
      });
  }, [editor, theirs, undecidable, authors, mine, comments]);

  const cards = placements.filter(
    (placement) => !isReply(placement) && (placement.kind !== 'custom' || placement.item.carded)
  );
  if (!editor || cards.length === 0) return null;

  const repliesTo = (placement: ReviewItemPlacement): readonly ReviewCommentPlacement[] =>
    placements.filter(
      (other): other is ReviewCommentPlacement =>
        other.kind === 'comment' &&
        (placement.kind === 'revision'
          ? other.parentRevisionId === placement.id
          : placement.kind === 'comment' && other.parentId === placement.id)
    );
  const nameOf = (author: string) => (own?.includes(author) ? ownName : author || 'Unknown author');

  return (
    <ol
      className={className ? `causal-review-rail ${className}` : 'causal-review-rail'}
      aria-label={label ?? 'Changes and comments'}
    >
      {cards.map((placement) => {
        const why =
          refused[placement.key] ??
          (placement.kind === 'revision' && placement.readOnly ? REVIEW_CANNOT_DECIDE : null);
        const what =
          placement.kind === 'revision'
            ? reviewChangeWords(placement)
            : placement.kind === 'comment'
              ? placement.resolved
                ? 'Comment, resolved'
                : 'Comment'
              : placement.item.title;
        return (
          <li
            key={placement.key}
            className={`causal-review-card causal-review-${placement.kind}`}
            data-review-key={placement.key}
            aria-current={placement.isActive ? 'true' : undefined}
          >
            <button
              type="button"
              className="causal-review-where"
              disabled={!placement.activatable}
              onClick={() => editor.setActiveReviewItem(placement.key)}
            >
              <span className="causal-review-author">{nameOf(placement.author)}</span>
              <span className="causal-review-what">{what}</span>
            </button>
            {placement.kind === 'revision' && placement.revisionKind === 'replace' ? (
              <p className="causal-review-text">
                <del>{placement.replacedText ?? ''}</del> <ins>{placement.text}</ins>
              </p>
            ) : placement.kind === 'revision' &&
              (placement.revisionKind === 'delete' || placement.revisionKind === 'moveFrom') ? (
              <p className="causal-review-text">
                <del>{placement.text}</del>
              </p>
            ) : placement.kind === 'revision' &&
              (placement.revisionKind === 'insert' || placement.revisionKind === 'moveTo') ? (
              <p className="causal-review-text">
                <ins>{placement.text}</ins>
              </p>
            ) : placement.text ? (
              <p className="causal-review-text">{placement.text}</p>
            ) : null}
            {repliesTo(placement).map((reply) => (
              <p key={reply.key} className="causal-review-reply">
                <span className="causal-review-author">{nameOf(reply.author)}</span> {reply.text}
              </p>
            ))}
            {placement.kind === 'revision' && !placement.readOnly ? (
              <div className="causal-review-decide">
                <button type="button" onClick={() => decide(placement.key, 'accept')}>
                  Accept
                </button>
                <button type="button" onClick={() => decide(placement.key, 'reject')}>
                  Reject
                </button>
              </div>
            ) : null}
            {why ? (
              <div className="causal-review-unresolved" role="status">
                <p>{why}</p>
                {unresolvedAction ?? null}
              </div>
            ) : null}
          </li>
        );
      })}
    </ol>
  );
}
