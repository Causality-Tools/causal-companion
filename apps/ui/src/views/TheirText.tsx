/**
 * The person's own name on a tracked change, as the editor writes it. Tracked text by anyone else is theirs: our
 * fork of the editor refuses an edit that would change it (S090), where upstream wrote the edit into their change,
 * under their name. The core's refusal of such a save stays behind it.
 */
export const OWN_TRACKED = { ownTrackedAuthors: ["You"] } as const;

/** The editor's event for an edit it refused because it fell in another party's tracked text. */
export const THEIR_TEXT_EVENT = "theirTrackedText";

/** Said when the editor refused such an edit, with Word one click away. */
export function TheirText({ onOpenInWord }: { onOpenInWord: () => void }) {
  return (
    <div className="their-text" role="status" aria-label="Another party's tracked change">
      <p>
        That text is another party's tracked change, so it is not edited here: an edit would be written into their
        change, under their name. Open the document in Word to accept or reject their change first.
      </p>
      <div className="form-buttons">
        <button type="button" onClick={onOpenInWord}>
          Open in Word
        </button>
      </div>
    </div>
  );
}
