// The window ranks and caps none of the graph's things (S301, ADR 0044): which things are drawn, and how many are
// not, the core chooses and hands over. This rule refuses, in the views, a sort or a slice of the graph's lists of
// things or links: `nodes`, `edges`, `links` or `things`, as an array or a map's values, sorted or sliced in the
// same expression, across lines. It cannot tell what the words of such a ranking are for, so a ranking that only
// chooses what a view labels, not what it draws, is named here one by one with its reason.
export const NAMED_RANKINGS = [
  // The 2D view writes the names of its best connected things only; every thing it is handed is drawn.
  { file: "views/GraphView.tsx", within: ".slice(0, LABELLED)", why: "which names the 2D view writes, not what it draws" },
  // The 3D view's label policy (S294): beyond so many things, only the best connected are named on the stage.
  { file: "views/stageGraph.ts", within: ".slice(0, NAMES_FOR_BEST)", why: "which names the 3D view writes, not what it draws" },
];

const RANKING = /\b(?:nodes|edges|links|things)\b(?:\.values\(\))?\]?\)?\s*\.(?:sort|toSorted|slice|splice)\s*\(/g;

/** The lines (from 1) of `text` where the graph's things are sorted or sliced, less the named rankings. */
export function graphRankings(file, text) {
  const found = [];
  for (const m of text.matchAll(RANKING)) {
    const after = text.slice(m.index, m.index + m[0].length + 240);
    if (NAMED_RANKINGS.some((n) => n.file === file && after.includes(n.within))) continue;
    found.push(text.slice(0, m.index).split("\n").length);
  }
  return found;
}
