// Causal Companion (ADR 0087, S178): our own review module, written against the open core's module seam
// (`contracts/modules.ts`) from the open core alone.
//
// The open core holds the whole review engine (the queue's derivation in the store, accept and reject, the
// markup's paint, suggesting mode) and leaves it switched off until a module registers a review contribution;
// upstream ships that module only in its Pro package, which this fork does not hold. This is ours: it hands the
// engine the store's own derivation, so `getReviewItems`, `acceptReviewItem`, `rejectReviewItem` and
// `setEditingMode('suggesting')` answer. It adds no custom cards, no compare and no dialogs, and the pane
// stays closed until a host opens it: the host draws the cards its own way. This file is ours.
import type { EditorModule } from '../contracts/modules.ts';
import { collectReviewItems, revisionItemsOf } from '../store/store/review-reads.ts';

/** The id the review module registers under. */
export const CAUSAL_REVIEW_MODULE_ID = 'review';

/**
 * A review module for `createDocxEditor({ modules })`: every pending tracked change and comment becomes a
 * review item a host can list, accept and reject, and the editor can be put in suggesting mode.
 */
export function createCausalReviewModule(): EditorModule {
  return {
    id: CAUSAL_REVIEW_MODULE_ID,
    review: {
      displayModes: ['all-markup', 'simple-markup', 'proposed', 'original'],
      pane: { opening: 'manual' },
      collectReviewItems,
      // The queue filtered to one paragraph: the changes whose every site lies in it.
      revisionItemsOfParagraph: (part, paragraphId) =>
        revisionItemsOf(part).filter(
          (item) =>
            item.ranges.length > 0 &&
            item.ranges.every(
              (range) =>
                range.start.paragraphId === paragraphId && range.end.paragraphId === paragraphId
            )
        ),
    },
  };
}
