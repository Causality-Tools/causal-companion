import { render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

vi.mock("../bindings", () => ({
  commands: { graphSlice: vi.fn() },
}));

vi.mock("./GraphPanel", () => ({
  GraphPanel: ({ slice }: { slice: { nodes: { id: string }[] } }) => <p>{slice.nodes.length} things</p>,
}));

import { commands } from "../bindings";
import { ProjectGraph } from "./ProjectGraph";

describe("the side panel's graph as a map builds it (S046)", () => {
  it("is read again in place as the map's extraction goes on", async () => {
    const slice = (n: number) => ({
      status: "ok" as const,
      data: { nodes: Array.from({ length: n }, (_, i) => ({ id: `n${i}` })), edges: [] },
    });
    vi.mocked(commands.graphSlice).mockResolvedValueOnce(slice(2) as never).mockResolvedValueOnce(slice(5) as never);
    const { rerender } = render(<ProjectGraph project="p1" onOpenEvidence={() => undefined} grown={0} />);
    expect(await screen.findByText("2 things")).toBeTruthy();
    rerender(<ProjectGraph project="p1" onOpenEvidence={() => undefined} grown={1} />);
    expect(await screen.findByText("5 things")).toBeTruthy();
    await waitFor(() => expect(commands.graphSlice).toHaveBeenCalledTimes(2));
    expect(screen.queryByText("Loading the graph…")).toBeNull();
  });
});
