// The room the page keeps beside its margins (S252). View state only: nothing here reads or changes the document.

/** The least the page may be, in px, before the project pane folds (`assumption`). */
export const PAGE_LEAST = 600;

/**
 * Whether the project pane folds: the page is narrower than it may be while the pane is open, unless the person
 * opened the pane themselves since there was last room, in which case their choice stands.
 */
export function foldsProject(pageWidth: number, projectOpen: boolean, byChoice: boolean): boolean {
  return projectOpen && !byChoice && pageWidth > 0 && pageWidth < PAGE_LEAST;
}
