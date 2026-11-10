import { useCallback, useState } from "react";
import { createCausalReviewModule } from "@docx-editor.dev/core";
import { ReviewRail } from "@docx-editor.dev/react";
import { OWN_TRACKED } from "./TheirText";

/**
 * Our fork's review module, given to the editor (S178): with it the editor lists each tracked change and
 * comment, accepts and rejects them, and can track the person's edits as theirs. It holds no state, so the
 * window has one.
 */
export const REVIEW_MODULES = [createCausalReviewModule()];

type Rail = Parameters<typeof ReviewRail>[0];
/** What the rail is given as the editor: the editor's own instance, as it said it was ready. */
export type ReviewEngine = NonNullable<Rail["editor"]>;

/** What the margin last said is pending of changes by anyone but the person. */
export type Pending = {
  /** How many there are. */
  theirs: number;
  /** How many of them cannot be decided here: they wait for Word. */
  undecidable: number;
  /** Whose they are, each name once; an empty name is a change with no author. */
  authors: readonly string[];
};

const NONE: Pending = { theirs: 0, undecidable: 0, authors: [] };

/**
 * What a view keeps of a document under review: the tracked changes by anyone but the person still to decide
 * (another party's, or the app's own, written under its name), and the last decision the editor refused. While
 * one that can be decided here is pending the editor tracks the person's edits as theirs, so an edit inside a
 * pending change is the person's own change beside it, never written into it; with none left to decide here,
 * the person edits plainly again, a change that waits for Word or not.
 */
export function useReviewing() {
  const [pending, setPending] = useState<Pending>(NONE);
  const [unresolved, setUnresolved] = useState<string | null>(null);
  const reset = useCallback(() => {
    setPending(NONE);
    setUnresolved(null);
  }, []);
  return {
    mode: pending.theirs > pending.undecidable ? ("suggesting" as const) : ("edit" as const),
    pending,
    unresolved,
    setPending,
    setUnresolved,
    reset,
  };
}

/**
 * The tracked changes and comments in the margin, a card each, with Accept and Reject on a change (S178). A
 * change the editor cannot decide says so on its card, with Open in Word.
 */
export function ReviewMargin({
  engine,
  onPending,
  onUnresolved,
  onOpenInWord,
}: {
  engine: ReviewEngine | null;
  /** The tracked changes by anyone but the person that are pending, each time that changes. */
  onPending: (pending: Pending) => void;
  /** A decision the editor refused, in the person's words. */
  onUnresolved: (words: string) => void;
  onOpenInWord: () => void;
}) {
  return (
    <ReviewRail
      editor={engine}
      className="word-review"
      own={OWN_TRACKED.ownTrackedAuthors}
      onPending={(p) => onPending({ theirs: p.theirs, undecidable: p.undecidable, authors: p.authors })}
      onUnresolved={(u) => onUnresolved(u.words)}
      unresolvedAction={
        <button type="button" onClick={onOpenInWord}>
          Open in Word
        </button>
      }
    />
  );
}

/** Whose the pending changes are, as the notice names them: up to three names, then "others". */
function byWhom(authors: readonly string[]): string {
  const names = authors.map((a) => a || "an unnamed author");
  if (names.length === 0) return "another author";
  const said = names.length > 3 ? [...names.slice(0, 3), "others"] : names;
  return said.length === 1 ? said[0] : `${said.slice(0, -1).join(", ")} and ${said[said.length - 1]}`;
}

/**
 * Said while tracked changes by anyone but the person are pending, naming whose they are: while one can be
 * decided here the person's edits are tracked as theirs; when all that are left wait for Word, they are not.
 */
export function Reviewing({ pending }: { pending: Pending }) {
  const { theirs, undecidable, authors } = pending;
  if (theirs === 0) return null;
  const count = (n: number) => (n === 1 ? "1 tracked change" : `${n} tracked changes`);
  return (
    <p className="reviewing" role="status" aria-label="Under review">
      {theirs > undecidable
        ? `${count(theirs)} by ${byWhom(authors)} ${theirs === 1 ? "is" : "are"} in this document. Accept or reject ` +
          `${theirs === 1 ? "it" : "each"} in the margin; until then your edits are tracked as yours.` +
          (undecidable > 0 ? ` ${undecidable} of them cannot be decided here: ${undecidable === 1 ? "its card says" : "their cards say"} why, with Open in Word.` : "")
        : `${count(theirs)} by ${byWhom(authors)} cannot be accepted or rejected here: ${theirs === 1 ? "its card says" : "their cards say"} why, ` +
          `with Open in Word. ${theirs === 1 ? "It is" : "They are"} kept as ${theirs === 1 ? "it is" : "they are"}, and your edits are not tracked.`}
    </p>
  );
}

/** Said when the editor refused a decision, with why and Word one click away. */
export function Unresolved({ words, onOpenInWord }: { words: string; onOpenInWord: () => void }) {
  return (
    <div className="their-text" role="status" aria-label="A change that could not be decided">
      <p>{words} It can be decided in Word.</p>
      <div className="form-buttons">
        <button type="button" onClick={onOpenInWord}>
          Open in Word
        </button>
      </div>
    </div>
  );
}
