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
// pass. This file is ours.
import { isContentRevisionKind, isRangeMarkerKind } from '../package/ooxml-shared.ts';
import type { OoxmlNode, OoxmlPart } from '../package/ooxml-tree.ts';
import { WML_NAMESPACE_URI } from '../package/ooxml-tree.ts';

/** The store's refusal: the transaction would have changed another author's tracked text. */
export const THEIR_TRACKED_TEXT = 'their-tracked-text';

const NONE: readonly string[] = Object.freeze([]);

/** Per set of own authors, each node's foreign tracked changes: trees share what an edit left alone. */
const held = new WeakMap<readonly string[], WeakMap<object, readonly string[]>>();

function authorOf(node: Exclude<OoxmlNode, { kind: 'textValue' }>): string {
  return (
    node.attributes.find(
      (attribute) =>
        attribute.namespaceUri === WML_NAMESPACE_URI && attribute.localName === 'author'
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

/** The tracked insertions and deletions under `node` by authors outside `own`, in document order. */
function theirsUnder(
  node: OoxmlNode,
  own: readonly string[],
  seen: WeakMap<object, readonly string[]>
): readonly string[] {
  if (node.kind === 'textValue' || node.children.length === 0) return NONE;
  const known = seen.get(node);
  if (known) return known;
  let found: string[] | null = null;
  if (isContentRevisionKind(node.kind)) {
    const author = authorOf(node);
    if (!own.includes(author)) {
      const content: string[] = [];
      contentOf(node, content);
      found = [`${node.kind}\u0000${author}\u0000${content.join('')}`];
    }
  }
  for (const child of node.children) {
    const inner = theirsUnder(child, own, seen);
    if (inner.length > 0) (found ??= []).push(...inner);
  }
  const result = found ?? NONE;
  seen.set(node, result);
  return result;
}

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
  for (const entry of theirsUnder(next.root, own, seen)) left.set(entry, (left.get(entry) ?? 0) + 1);
  for (const entry of before) {
    const count = left.get(entry) ?? 0;
    if (count === 0) return false;
    left.set(entry, count - 1);
  }
  return true;
}
