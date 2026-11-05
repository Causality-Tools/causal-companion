import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ProjectRail } from "./ProjectRail";

describe("the project rail", () => {
  it("marks a project another process holds, in plain words, and lists the rest as usual", () => {
    render(
      <ProjectRail
        projects={[
          { id: "p1", name: "Demo", folder: null, documents: 0, mapped: false, unavailable: "Open in the harness command." },
          { id: "p2", name: "Other", folder: "/other", documents: 3, mapped: true },
        ]}
        selectedId={null}
        onSelect={vi.fn()}
      />,
    );
    expect(screen.getByText("Open in the harness command.")).toBeTruthy();
    expect(screen.getByText("3 documents")).toBeTruthy();
    expect(screen.queryByText("0 documents · not mapped yet")).toBeNull();
  });
});
