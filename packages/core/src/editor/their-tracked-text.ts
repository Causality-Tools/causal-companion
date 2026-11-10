// Causal Companion (ADR 0087, S090): another author's tracked text, as the editor answers for it.
//
// The store keeps it (`store/store/their-tracked-text.ts`): a write that would change it commits
// nothing. Here is what a host sees of that: the sentence a refused command carries, the same
// answer from `can` before the command runs, and one `theirTrackedText` event each time an edit
// is refused, whichever way it came (a key, the clipboard, a command), so the host can say why.
// This file is ours.
import type { EditorCommand, ExecResult } from '../contracts/editor.ts';
import { findNode } from '../store/package/ooxml-edit.ts';
import { isContentRevisionKind } from '../store/package/ooxml-shared.ts';
import type { OoxmlNode } from '../store/package/ooxml-tree.ts';
import { WML_NAMESPACE_URI } from '../store/package/ooxml-tree.ts';
import { THEIR_TRACKED_TEXT } from '../store/store/their-tracked-text.ts';
import { paragraphOffsetIndex } from '../store/store/tree-op-segments.ts';
import type { PaginatedSurface } from './paginated-surface-contract.ts';
import { partOfNodeId } from './surface-scope.ts';

export { THEIR_TRACKED_TEXT };

/** What a refused command and `snapshot().lastRejection` say. */
export const THEIR_TRACKED_TEXT_REASON =
  "this text is another author's tracked change; it cannot be changed here";

const refusal = (): Exclude<ExecResult, { ok: true }> => ({
  ok: false,
  code: 'locked',
  reason: THEIR_TRACKED_TEXT_REASON,
});

/** The spans of one paragraph that are tracked insertions or deletions by authors outside `own`. */
function theirSpansIn(
  paragraph: Extract<OoxmlNode, { kind: 'paragraph' }>,
  own: readonly string[]
): { start: number; end: number }[] {
  const offsets = paragraphOffsetIndex(paragraph);
  const spans: { start: number; end: number }[] = [];
  const walk = (nodes: readonly OoxmlNode[]): void => {
    for (const node of nodes) {
      if (node.kind === 'textValue' || node.kind === 'run') continue;
      if (isContentRevisionKind(node.kind)) {
        const author =
          node.attributes.find(
            (a) => a.namespaceUri === WML_NAMESPACE_URI && a.localName === 'author'
          )?.value ?? '';
        const span = own.includes(author) ? null : offsets.spanOf(node);
        if (span && span.end > span.start) {
          spans.push({ start: span.start, end: span.end });
          continue;
        }
      }
      walk(node.children);
    }
  };
  walk(paragraph.children);
  return spans;
}

/**
 * The refusal for a command that types, pastes, cuts, deletes or puts in a break where the
 * selection sits in another author's tracked text, or null. It answers `can` and saves the
 * command its work; the store's own check is the rule, and decides every case this one leaves
 * (a selection over several paragraphs, the edge of their text, any other command, the keys
 * that reach the surface without a command: Tab, Enter and the breaks, and every edit made in
 * suggesting mode, which is written beside their text and not into it).
 */
export function theirTrackedTextRefusal(
  command: EditorCommand,
  surface: PaginatedSurface,
  own: readonly string[] | undefined
): Exclude<ExecResult, { ok: true }> | null {
  if (!own) return null;
  // In suggesting mode an edit inside their change is written beside it, as a tracked change of
  // the person's own (S178): the store decides, on what the edit would leave.
  if (surface.editingMode() === 'suggest') return null;
  if (
    command.type !== 'insertText' &&
    command.type !== 'paste' &&
    command.type !== 'pasteWithoutFormatting' &&
    command.type !== 'deleteText' &&
    command.type !== 'cut' &&
    command.type !== 'insertBreak'
  )
    return null;
  const { anchor, head } = surface.state().selection;
  if (anchor.paragraphId !== head.paragraphId) return null;
  const part = partOfNodeId(surface.session, head.paragraphId);
  const paragraph = part ? findNode(part, head.paragraphId) : null;
  if (!paragraph || paragraph.kind !== 'paragraph') return null;
  const start = Math.min(anchor.offset, head.offset);
  const end = Math.max(anchor.offset, head.offset);
  const touched = theirSpansIn(paragraph, own).some((span) =>
    start === end ? span.start < start && start < span.end : start < span.end && end > span.start
  );
  return touched ? refusal() : null;
}

/**
 * One `theirTrackedText` event for each refused edit. The surface reports a refused commit as it
 * happens; inside a command that waits for the command to end, so a command the gate refused and
 * one the store refused each say it once, and each answers with the refusal.
 */
export function createTheirTrackedTextNotice(emit: () => void): {
  /** A refusal the surface reported, by its raw reason. */
  refused(raw: string): void;
  /** Wraps `exec`, as the diagnostics do. */
  attach(editor: { exec: (command: never, options?: never) => ExecResult }): void;
} {
  let depth = 0;
  let seen = false;
  return {
    refused(raw) {
      if (raw !== THEIR_TRACKED_TEXT) return;
      if (depth > 0) seen = true;
      else emit();
    },
    attach(editor) {
      const execNow = editor.exec;
      editor.exec = (command, options) => {
        if (depth === 0) seen = false;
        depth += 1;
        let result: ExecResult;
        try {
          result = execNow(command, options);
        } finally {
          depth -= 1;
        }
        if (depth > 0) return result;
        const kept = seen;
        seen = false;
        if (kept || (!result.ok && result.reason === THEIR_TRACKED_TEXT_REASON)) emit();
        // A command whose only write the store refused answers "nothing changed"; say why instead.
        return kept && result.ok && !result.changed ? refusal() : result;
      };
    },
  };
}
