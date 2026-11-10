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

/**
 * What a view keeps of a document under review: how many tracked changes by anyone else are still to decide,
 * and the last decision the editor refused. While another party's change is pending the editor tracks the
 * person's edits as theirs, so an edit inside their change is the person's own change beside it, never
 * written into theirs; with none left, the person edits plainly again.
 */
export function useReviewing() {
  const [theirs, setTheirs] = useState(0);
  const [unresolved, setUnresolved] = useState<string | null>(null);
  const reset = useCallback(() => {
    setTheirs(0);
    setUnresolved(null);
  }, []);
  return {
    mode: theirs > 0 ? ("suggesting" as const) : ("edit" as const),
    theirs,
    unresolved,
    setTheirs,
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
  onTheirs,
  onUnresolved,
  onOpenInWord,
}: {
  engine: ReviewEngine | null;
  /** How many tracked changes by anyone but the person are pending, each time it changes. */
  onTheirs: (pending: number) => void;
  /** A decision the editor refused, in the person's words. */
  onUnresolved: (words: string) => void;
  onOpenInWord: () => void;
}) {
  return (
    <ReviewRail
      editor={engine}
      className="word-review"
      own={OWN_TRACKED.ownTrackedAuthors}
      onPending={(pending) => onTheirs(pending.theirs)}
      onUnresolved={(u) => onUnresolved(u.words)}
      unresolvedAction={
        <button type="button" onClick={onOpenInWord}>
          Open in Word
        </button>
      }
    />
  );
}

/** Said while another party's tracked changes are pending: the person's edits are tracked as theirs. */
export function Reviewing({ theirs }: { theirs: number }) {
  if (theirs === 0) return null;
  return (
    <p className="reviewing" role="status" aria-label="Under review">
      {theirs === 1 ? "Another party's tracked change is" : `${theirs} tracked changes by another party are`} in this
      document. Accept or reject each in the margin; until then your edits are tracked as yours.
    </p>
  );
}

/** Said when the editor refused a decision, with why and Word one click away. */
export function Unresolved({ words, onOpenInWord }: { words: string; onOpenInWord: () => void }) {
  return (
    <div className="their-text" role="status" aria-label="A change that could not be decided">
      <p>{words} Open the document in Word to decide it there.</p>
      <div className="form-buttons">
        <button type="button" onClick={onOpenInWord}>
          Open in Word
        </button>
      </div>
    </div>
  );
}
