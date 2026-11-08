/** What each anchored claim's state means to the person (S090). */
export function claimWords(state: string): string {
  switch (state) {
    case "standing":
      return "Stands on its sources";
    case "edited":
      return "Edited by you; check the source";
    default:
      return "No longer tracked";
  }
}
