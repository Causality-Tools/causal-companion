import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ProjectRail } from "./ProjectRail";

describe("the project rail", () => {
  it("marks a project another process holds, in plain words, and lists the rest as usual", () => {
    render(
      <ProjectRail
        projects={[
          { id: "p1", name: "Demo", folder: null, documents: 0, mapped: false, private: false, unavailable: "Open in the harness command." },
          { id: "p2", name: "Other", folder: "/other", documents: 3, mapped: true, private: false },
        ]}
        selectedId={null}
        onSelect={vi.fn()}
      />,
    );
    expect(screen.getByText("Open in the harness command.")).toBeTruthy();
    expect(screen.getByText("3 documents")).toBeTruthy();
    expect(screen.queryByText("0 documents · not mapped yet")).toBeNull();
  });

  it("marks a Private project, and no other", () => {
    render(
      <ProjectRail
        projects={[
          { id: "p1", name: "Apart", folder: "/apart", documents: 2, mapped: true, private: true },
          { id: "p2", name: "Open", folder: "/open", documents: 3, mapped: true, private: false },
        ]}
        selectedId={null}
        onSelect={vi.fn()}
      />,
    );
    expect(screen.getByRole("button", { name: /^Apart\s?· Private/ })).toBeTruthy();
    expect(screen.getByRole("button", { name: /^Open/ }).textContent).not.toContain("Private");
  });
});
