// Causal Companion (ADR 0087, S090): another author's tracked text is theirs to change.
//
// A host that names the person's own authors (`ContentLockPolicy.ownTrackedAuthors`) asks that the
// text of every tracked insertion and deletion by anyone else stays as it is: an edit inside one
// would be written into their change, under their name. The store checks it where a transaction
// commits, on the trees it is about to publish, so every lane answers alike: typing, deleting,
// pasting, cutting, a drag, an accept or a reject, a host's own ops.
//
// What must stay is each such change's kind, author and text. Formatting inside it, text beside
// it and a paragraph split or joined beside it leave all three as they were, and pass. This file
// is ours.
import { isContentRevisionKind } from '../package/ooxml-shared.ts';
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

function textOf(node: OoxmlNode): string {
  if (node.kind === 'textValue') return node.value;
  let text = '';
  for (const child of node.children) text += textOf(child);
  return text;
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
    if (!own.includes(author)) found = [`${node.kind}\u0000${author}\u0000${textOf(node)}`];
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
 * outside `own`, each with its kind, author and text. A part with none passes whatever is done.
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
