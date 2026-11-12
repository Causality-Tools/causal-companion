import { render } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { Thread } from "./Thread";

const ignore = () => undefined;

describe("the thread", () => {
  it("scrolls a question just asked into view, and not a turn read back from the chat", () => {
    const scrolled = vi.fn();
    Element.prototype.scrollIntoView = scrolled;
    const { rerender } = render(
      <Thread
        turns={[{ id: 1, question: "Earlier", frames: [], answer: null }]}
        onOpenCitation={ignore}
        onAskAgainInFull={ignore}
        onApprove={ignore}
        onDeny={ignore}
      />,
    );
    expect(scrolled).not.toHaveBeenCalled();
    rerender(
      <Thread
        turns={[
          { id: 1, question: "Earlier", frames: [], answer: null },
          { question: "Rewrite this more plainly", frames: [], answer: null },
        ]}
        onOpenCitation={ignore}
        onAskAgainInFull={ignore}
        onApprove={ignore}
        onDeny={ignore}
      />,
    );
    expect(scrolled).toHaveBeenCalledTimes(1);
  });
});
