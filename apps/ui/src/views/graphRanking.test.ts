// S301: the window ranks and caps none of the graph's things; the no-logic lint refuses a sort or a slice of them
// in the views, and passes the two label choices it names.
import { describe, expect, it } from "vitest";
import { graphRankings, NAMED_RANKINGS } from "../../scripts/graph-ranking.mjs";

describe("the no-logic rule against ranking the graph's things in the views (S301)", () => {
  it("refuses a sort or a slice of the graph's things or links, on one line or across lines", () => {
    const capped = [
      "const order = [...feed.nodes.keys()];",
      "const drawn = slice.nodes.slice(0, 2000);",
      "const best = [...feed.nodes.values()].sort((a, b) => degree(b) - degree(a));",
      "const kept = [...slice.edges]",
      "  .toSorted((a, b) => a.id.localeCompare(b.id))",
      "things.splice(2000);",
    ].join("\n");
    expect(graphRankings("views/graphFeed.ts", capped)).toEqual([2, 3, 4, 6]);
  });

  it("passes what does not rank the graph's things, and the named label choices only in their own files", () => {
    const fine = ["const words = n.label.slice(0, 20);", "const kinds = [...new Set(kinds)].sort();", "const all = [...feed.nodes.values()];"].join("\n");
    expect(graphRankings("views/graphFeed.ts", fine)).toEqual([]);
    const label = "const hubs = [...slice.nodes]\n  .sort((a, b) => b.w - a.w)\n  .slice(0, LABELLED)";
    expect(graphRankings("views/GraphView.tsx", label)).toEqual([]);
    expect(graphRankings("views/Graph3D.tsx", label)).toEqual([1]);
    expect(NAMED_RANKINGS.map((n) => n.file)).toEqual(["views/GraphView.tsx", "views/stageGraph.ts"]);
  });
});
