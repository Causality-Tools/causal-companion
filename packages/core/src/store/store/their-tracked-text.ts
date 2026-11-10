// Causal Companion (ADR 0087, S090): another author's tracked text is theirs to change.
//
// A host that names the person's own authors (`ContentLockPolicy.ownTrackedAuthors`) asks that
// every tracked insertion and deletion by anyone else stays as it is: an edit inside one would
// be written into their change, under their name. The store checks it where a transaction
// commits, on the trees it is about to publish, so every lane answers alike: typing, deleting,
// pasting, cutting, a tab, a break, a drag, an accept or a reject, a host's own ops.
//
// What must stay is each such change's kind, author and what it holds, in order: its letters and
// everything else a reader sees in it (a tab, a break and its type, a picture, a note's mark, a
// field). Formatting inside it, runs split or joined, a comment or a bookmark anchored on it,
// text beside it and a paragraph split or joined beside it leave all of that as it was, and
// pass.
//
// Two things more pass, since the fork reviews tracked changes itself (S178). A change of theirs
// may come to lie in pieces with only the person's own tracked changes between them, each piece
// still theirs: that is how an edit inside it is written in suggesting mode, as a change of the
// person's own beside what they wrote, where editing mode would write into it. And the person's
// own decision on a change, an accept or a reject asked through the review commands, is theirs
// to make: it runs inside {@link decidingTrackedChanges}, where a change of theirs may go but
// none may be changed ({@link theirTrackedTextDecided}). This file is ours.
import { isContentRevisionKind, isRangeMarkerKind } from '../package/ooxml-shared.ts';
import type { OoxmlNode, OoxmlPart } from '../package/ooxml-tree.ts';
import { WML_NAMESPACE_URI } from '../package/ooxml-tree.ts';

/** The store's refusal: the transaction would have changed another author's tracked text. */
export const THEIR_TRACKED_TEXT = 'their-tracked-text';

/** One tracked change of theirs, or the pieces of one that lie together. */
interface Theirs {
  readonly kind: string;
  readonly author: string;
  readonly date: string;
  readonly content: string;
}

const NONE: readonly Theirs[] = Object.freeze([]);

/** Per set of own authors, each node's foreign tracked changes: trees share what an edit left alone. */
const held = new WeakMap<readonly string[], WeakMap<object, readonly Theirs[]>>();

let deciding = 0;

/**
 * Runs `decide`, a review decision the person asked for (an accept or a reject): what it commits
 * is held to {@link theirTrackedTextDecided}, since deciding another author's change is how it
 * stops being theirs.
 */
export function decidingTrackedChanges<T>(decide: () => T): T {
  deciding += 1;
  try {
    return decide();
  } finally {
    deciding -= 1;
  }
}

/** Whether a review decision is being committed now. */
export function isDecidingTrackedChanges(): boolean {
  return deciding > 0;
}

function attributeOf(node: Exclude<OoxmlNode, { kind: 'textValue' }>, name: string): string {
  return (
    node.attributes.find(
      (attribute) => attribute.namespaceUri === WML_NAMESPACE_URI && attribute.localName === name
    )?.value ?? ''
  );
}

/** Between two things a change holds that are not letters, so neither reads as text. */
const ATOM = '\u0001';

/** Generic marks that hold nothing a reader sees: an anchor's end, a proofing or layout hint. */
const UNSEEN = new Set([
  'bookmarkStart',
  'bookmarkEnd',
  'commentRangeStart',
  'commentRangeEnd',
  'permStart',
  'permEnd',
  'proofErr',
  'lastRenderedPageBreak',
]);

/** Marks that take no room and anchor something else: a comment, a bookmark, a move's range. */
function isAnchor(node: Exclude<OoxmlNode, { kind: 'textValue' }>): boolean {
  return (
    node.kind === 'bookmarkStart' ||
    node.kind === 'bookmarkEnd' ||
    node.kind === 'commentReference' ||
    isRangeMarkerKind(node.kind) ||
    (node.kind === 'generic' &&
      node.namespaceUri === WML_NAMESPACE_URI &&
      UNSEEN.has(node.localName))
  );
}

/** Properties: how a run or a paragraph looks, never what it holds. */
function isProperties(node: Exclude<OoxmlNode, { kind: 'textValue' }>): boolean {
  if (node.kind === 'runProperties' || node.kind === 'paragraphProperties') return true;
  return (
    node.kind === 'generic' &&
    node.namespaceUri === WML_NAMESPACE_URI &&
    (node.localName === 'rPr' || node.localName === 'pPr')
  );
}

/**
 * What a tracked change holds, in order: its letters as they are, and each other thing in it
 * named between {@link ATOM}s, with its own attributes where they say which it is (a break's
 * type) and with whatever it holds in turn. Runs, links and changes nested in it are looked
 * through; properties and anchors are not part of it.
 */
function contentOf(node: OoxmlNode, into: string[]): void {
  if (node.kind === 'textValue') {
    into.push(node.value);
    return;
  }
  if (isProperties(node) || isAnchor(node)) return;
  const through =
    node.kind === 'run' ||
    node.kind === 'text' ||
    node.kind === 'deletedText' ||
    node.kind === 'hyperlink' ||
    isContentRevisionKind(node.kind);
  if (through) {
    // White space between the elements of a run, a link or a change is how the file was laid out.
    const letters = node.kind === 'text' || node.kind === 'deletedText';
    for (const child of node.children)
      if (letters || child.kind !== 'textValue') contentOf(child, into);
    return;
  }
  into.push(ATOM, node.localName);
  for (const attribute of node.attributes)
    if (attribute.localName === 'type' || attribute.localName === 'clear')
      into.push(' ', attribute.localName, '=', attribute.value);
  // A picture is one thing: resizing it is formatting, taking it away is not.
  if (node.kind !== 'drawing') for (const child of node.children) contentOf(child, into);
  into.push(ATOM);
}

/**
 * The tracked insertions and deletions under `node` by authors outside `own`, in document order.
 * Pieces of one change (the same kind, author and date) that lie side by side under one parent,
 * with nothing between them but tracked changes of the person's own and marks that hold nothing,
 * are one entry: what they hold together is what is kept.
 */
function theirsUnder(
  node: OoxmlNode,
  own: readonly string[],
  seen: WeakMap<object, readonly Theirs[]>
): readonly Theirs[] {
  if (node.kind === 'textValue' || node.children.length === 0) return NONE;
  const known = seen.get(node);
  if (known) return known;
  let found: Theirs[] | null = null;
  if (isContentRevisionKind(node.kind)) {
    const author = attributeOf(node, 'author');
    if (!own.includes(author)) {
      const content: string[] = [];
      contentOf(node, content);
      found = [{ kind: node.kind, author, date: attributeOf(node, 'date'), content: content.join('') }];
    }
  }
  // The index in `found` of the last piece of theirs among these children, while only the
  // person's own changes and empty marks have come after it.
  let open = -1;
  for (const child of node.children) {
    if (child.kind === 'textValue') continue;
    const inner = theirsUnder(child, own, seen);
    const revision = isContentRevisionKind(child.kind);
    const theirs = revision && inner.length > 0 && !own.includes(attributeOf(child, 'author'));
    if (theirs) {
      const piece = inner[0]!;
      const last = open >= 0 ? found![open]! : null;
      if (
        last &&
        last.kind === piece.kind &&
        last.author === piece.author &&
        last.date === piece.date
      ) {
        found![open] = { ...last, content: last.content + piece.content };
        if (inner.length > 1) found!.push(...inner.slice(1));
        // What it holds of others' in turn lies after the piece it joined.
        if (inner.length > 1) open = -1;
        continue;
      }
      found ??= [];
      open = found.length;
      found.push(...inner);
      if (inner.length > 1) open = -1;
      continue;
    }
    if (inner.length > 0) (found ??= []).push(...inner);
    // A change of the person's own, an anchor or properties between two pieces leaves them one.
    if (!(revision || isAnchor(child) || isProperties(child)) || inner.length > 0) open = -1;
  }
  const result = found ?? NONE;
  seen.set(node, result);
  return result;
}

const entryOf = (theirs: Theirs): string =>
  `${theirs.kind}\u0000${theirs.author}\u0000${theirs.date}\u0000${theirs.content}`;

/**
 * Whether `next` still holds every tracked insertion and deletion `previous` held by an author
 * outside `own`, each with its kind, author and what it holds. A part with none passes whatever
 * is done.
 */
export function theirTrackedTextKept(
  previous: OoxmlPart,
  next: OoxmlPart | undefined,
  own: readonly string[]
): boolean {
  if (next === previous) return true;
  let seen = held.get(own);
  if (!seen) held.set(own, (seen = new WeakMap()));
  const before = theirsUnder(previous.root, own, seen);
  if (before.length === 0) return true;
  if (!next) return false;
  const left = new Map<string, number>();
  for (const theirs of theirsUnder(next.root, own, seen)) {
    const entry = entryOf(theirs);
    left.set(entry, (left.get(entry) ?? 0) + 1);
  }
  for (const theirs of before) {
    const entry = entryOf(theirs);
    const count = left.get(entry) ?? 0;
    if (count === 0) return false;
    left.set(entry, count - 1);
  }
  return true;
}

/**
 * The rule for a review decision the person asked for ({@link decidingTrackedChanges}): a change
 * of theirs may go, whole or a piece of it, since that is what deciding it does, but each one
 * `next` holds is one `previous` held or a piece of one, with its kind, author and date. So a
 * decision on a change of the person's own that would take letters out of theirs, or put some
 * in, is refused as an edit is.
 */
export function theirTrackedTextDecided(
  previous: OoxmlPart,
  next: OoxmlPart | undefined,
  own: readonly string[]
): boolean {
  if (next === previous || !next) return true;
  let seen = held.get(own);
  if (!seen) held.set(own, (seen = new WeakMap()));
  const after = theirsUnder(next.root, own, seen);
  if (after.length === 0) return true;
  const before = theirsUnder(previous.root, own, seen);
  return after.every((now) =>
    before.some(
      (was) =>
        was.kind === now.kind &&
        was.author === now.author &&
        was.date === now.date &&
        was.content.includes(now.content)
    )
  );
}
