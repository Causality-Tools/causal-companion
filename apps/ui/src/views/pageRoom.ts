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

/** Under this width the window is narrow, and the project pane folds itself (S270, `assumption`). */
export const WINDOW_NARROW = 1200;

/**
 * Whether the page needs the project pane's room (S270): the page's margins show (the review rail, the claims),
 * or the window is narrow. The pane then folds to its edge unless the person opened it themselves, and it comes
 * back by itself when this no longer holds, since nothing of the fold is kept.
 */
export function needsRoom(margins: boolean, windowWidth: number): boolean {
  return margins || (windowWidth > 0 && windowWidth < WINDOW_NARROW);
}

/** Whether the project pane is drawn: open, and either there is room or the person opened it themselves. */
export function showsProject(open: boolean, tight: boolean, byPerson: boolean): boolean {
  return open && (!tight || byPerson);
}
