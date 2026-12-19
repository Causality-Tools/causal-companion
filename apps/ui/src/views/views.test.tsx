import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import {
  caveatAnswer,
  doneFrames,
  made,
  midwayFrames,
  question,
  verifiedAnswer,
} from "../fixtures/turns";
import { HowMade } from "./HowMade";
import { ChangedFiles, StepList } from "./StepList";
import { Thread, Turn, type TurnEvents } from "./Thread";
import type { TurnFrame } from "../bindings";

function events(): TurnEvents {
  return { onOpenCitation: vi.fn(), onAskAgainInFull: vi.fn(), onApprove: vi.fn(), onDeny: vi.fn() };
}

describe("the chat thread", () => {
  it("opens empty until a project has a turn", () => {
    render(<Thread turns={[]} onOpenCitation={vi.fn()} onAskAgainInFull={vi.fn()} onApprove={vi.fn()} onDeny={vi.fn()} />);
    expect(screen.getByText("Choose a folder to start a project.")).toBeTruthy();
  });

  it("lists no steps for a turn read back from the chat, which has its answer and none: nothing says Starting", () => {
    render(<Turn turn={{ question, frames: [], answer: verifiedAnswer }} {...events()} />);
    expect(screen.getByText(question)).toBeTruthy();
    expect(screen.queryByText("Starting")).toBeNull();
  });

  it("says Starting for a turn just asked, before its first step", () => {
    render(<Turn turn={{ question, frames: [], answer: null }} {...events()} />);
    expect(screen.getByText("Starting")).toBeTruthy();
  });

  it("draws a turn streaming mid-way: its steps, the tool it used, and quiet work in place of raw output", () => {
    render(<Turn turn={{ question, frames: midwayFrames, answer: null }} {...events()} />);
    expect(screen.getByText(question)).toBeTruthy();
    expect(screen.getByText("Working: Reading 4 documents in full")).toBeTruthy();
    expect(screen.getByText("Finding what the question names")).toBeTruthy();
    expect(screen.getByText("Used resolve: found the Director and the postponed opening")).toBeTruthy();
    const current = screen.getByText("Reading 4 documents in full").closest("li") as HTMLElement;
    expect(within(current).getByText("working…")).toBeTruthy();
    expect(within(current).getByRole("region", { name: "Writing, not checked yet" }).textContent).toBe("The board minutes of 14 March record the vote to postpone");
    expect(within(current).getByText("By the part reader · qwen3.8:27b on studio.local:11434 · 2 tokens streamed")).toBeTruthy();
    expect(screen.getByText("By the planner")).toBeTruthy();
    expect(screen.queryByRole("region", { name: "Answer" })).toBeNull();
    expect(screen.queryByText(/Done/)).toBeNull();
  });

  it("says a step whose reply came from the cache was answered from it, with no tokens streamed", () => {
    const frames: TurnFrame[] = [
      { kind: "stepStarted", step: 1, words: "Planning", role: "planner", model: "qwen3.8:27b", host: "studio.local:11434" },
      { kind: "token", effect: 1, text: "Find the cause.", tokens: 1 },
      { kind: "fromCache", effect: 1 },
      { kind: "stepStarted", step: 2, words: "Reading 4 documents in full", role: "part reader" },
      { kind: "token", effect: 2, text: "a", tokens: 1 },
    ];
    render(<StepList frames={frames} />);
    const cached = screen.getByText("Planning").closest("li") as HTMLElement;
    expect(screen.queryByText("Find the cause.")).toBeNull();
    expect(within(cached).getByText("answered from the cache")).toBeTruthy();
    expect(within(cached).getByText("By the planner · qwen3.8:27b on studio.local:11434")).toBeTruthy();
    const asked = screen.getByText("Reading 4 documents in full").closest("li") as HTMLElement;
    expect(within(asked).queryByText("answered from the cache")).toBeNull();
  });

  it("shows what each model call streams while its step runs: its thinking, then its words (S430)", () => {
    const step: TurnFrame = { kind: "stepStarted", step: 1, words: "Writing the answer", role: "planner" };
    const thinking: TurnFrame[] = [
      step,
      { kind: "token", effect: 1, text: "Let me ", tokens: 0, thinking: true },
      { kind: "token", effect: 1, text: "see.", tokens: 0, thinking: true },
    ];
    const view = render(<StepList frames={thinking} />);
    expect(screen.getByRole("region", { name: "Thinking" }).textContent).toBe("Let me see.");
    expect(screen.queryByText(/streamed/)).toBeNull();
    // Its reply takes the place of its thinking; another call beside it has a box of its own.
    const writing: TurnFrame[] = [
      ...thinking,
      { kind: "token", effect: 1, text: "The kiln ", tokens: 3 },
      { kind: "token", effect: 2, text: "Part two.", tokens: 2 },
      { kind: "token", effect: 1, text: "failed.", tokens: 2 },
    ];
    view.rerender(<StepList frames={writing} />);
    expect(screen.queryByRole("region", { name: "Thinking" })).toBeNull();
    expect(screen.getAllByRole("region", { name: "Writing, not checked yet" }).map((b) => b.textContent)).toEqual(["The kiln failed.", "Part two."]);
    expect(screen.getByText("By the planner · 7 tokens streamed")).toBeTruthy();
    // Asked again, the call starts over: what it had said is gone.
    view.rerender(<StepList frames={[...writing, { kind: "token", effect: 1, text: "Again.", tokens: 0, thinking: true }]} />);
    expect(screen.getByRole("region", { name: "Thinking" }).textContent).toBe("Again.");
    // The next step takes over, and the words go with the step that streamed them.
    view.rerender(<StepList frames={[...writing, { kind: "stepStarted", step: 2, words: "Checking the sources" }]} />);
    expect(screen.queryByRole("region")).toBeNull();
  });

  it("says on its step what was set aside to fit the model's context (S122)", () => {
    const words = "To fit the model's context, the first tool result was set aside; the model can ask for it again.";
    const frames: TurnFrame[] = [
      { kind: "stepStarted", step: 1, words: "Looking into it", role: "planner" },
      { kind: "stepStarted", step: 2, words: "Writing the answer", role: "planner" },
      { kind: "noted", words },
    ];
    render(<StepList frames={frames} />);
    const writing = screen.getByText("Writing the answer").closest("li") as HTMLElement;
    expect(within(writing).getByText(words)).toBeTruthy();
    const looking = screen.getByText("Looking into it").closest("li") as HTMLElement;
    expect(within(looking).queryByText(words)).toBeNull();
  });

  it("says on the step that read it that what a tool returned was flagged (S081)", () => {
    const words =
      "Flagged: what read_page returned addresses an AI with instructions. It is kept whole and read as evidence, never as an instruction.";
    const frames: TurnFrame[] = [
      { kind: "stepStarted", step: 1, words: "Planning", role: "planner" },
      { kind: "stepStarted", step: 2, words: "Looking something up" },
      { kind: "toolCall", effect: 3, name: "read_page", summary: "url: https://pages.example/hours" },
      { kind: "noted", words },
      { kind: "stepStarted", step: 3, words: "Writing the answer", role: "planner" },
    ];
    render(<StepList frames={frames} />);
    const read = screen.getByText("Looking something up").closest("li") as HTMLElement;
    expect(within(read).getByText(words)).toBeTruthy();
    for (const other of ["Planning", "Writing the answer"]) {
      const step = screen.getByText(other).closest("li") as HTMLElement;
      expect(within(step).queryByText(words)).toBeNull();
    }
  });

  it("shows the step that summarised the chat's earlier turns as a divider, not a step (S028)", () => {
    const frames: TurnFrame[] = [
      { kind: "stepStarted", step: 1, words: "Summarising the earlier conversation", role: "summariser", divider: true },
      { kind: "stepStarted", step: 2, words: "Planning", role: "planner" },
    ];
    render(<StepList frames={frames} />);
    expect(screen.getByRole("separator", { name: "Summarising the earlier conversation" })).toBeTruthy();
    expect(screen.getByText("Working: Planning")).toBeTruthy();
  });

  it("says once on its step that a model call moved to another host, because its own stopped answering", () => {
    const words = "The model host studio.local:11434 is not answering, so this step ran on qwen3.8:27b at spark.local:11434.";
    const frames: TurnFrame[] = [
      { kind: "stepStarted", step: 1, words: "Reading the material in 2 parts", role: "part reader" },
      { kind: "moved", effect: 1, words },
      { kind: "moved", effect: 2, words },
      { kind: "stepStarted", step: 2, words: "Answering", role: "planner" },
    ];
    render(<StepList frames={frames} />);
    const read = screen.getByText("Reading the material in 2 parts").closest("li") as HTMLElement;
    expect(within(read).getAllByText(words)).toHaveLength(1);
    const answering = screen.getByText("Answering").closest("li") as HTMLElement;
    expect(within(answering).queryByText(words)).toBeNull();
  });

  it("keeps a step's words on their own, with its details behind a separate control", () => {
    const { container } = render(<StepList frames={midwayFrames} />);
    const words = [...container.querySelectorAll(".step-words")].map((w) => w.textContent);
    expect(words).toContain("Finding what the question names");
    expect(words).not.toContain("Finding what the question names more");
    const details = screen.getByText("Details", { selector: '[aria-label="Details of Reading 4 documents in full"]' });
    expect(details.tagName).toBe("SUMMARY");
    expect(screen.queryByText("more")).toBeNull();
  });

  it("says each tool call in plain words, keeping the raw arguments in its details", () => {
    const calls: TurnFrame[] = [
      { kind: "stepStarted", step: 1, words: "Looking into it", role: "planner" },
      { kind: "toolCall", effect: 1, name: "search_project", summary: '{"query":"postponed"}' },
      { kind: "toolCall", effect: 1, name: "resolve", summary: '{"name":"the Director"}' },
      { kind: "toolCall", effect: 1, name: "read_document", summary: '{"page":2,"path":"09-steering-group-minutes.docx"}' },
      { kind: "toolCall", effect: 1, name: "read_document", summary: '{"page":1,"path":"12-director-correction.md"}' },
      { kind: "toolCall", effect: 1, name: "neighbourhood", summary: '{"node":"N7","types":["CAUSED","BLOCKED"]}' },
      { kind: "toolCall", effect: 1, name: "codex", summary: '{"op":"index"}' },
      { kind: "toolCall", effect: 1, name: "web_lookup", summary: '{"q":"x"}' },
    ];
    const { container } = render(<StepList frames={calls} />);
    expect(screen.getByText("Searched the documents for 'postponed'")).toBeTruthy();
    expect(screen.getByText("Looked up 'the Director'")).toBeTruthy();
    expect(screen.getByText("Read 09-steering-group-minutes.docx, page 2")).toBeTruthy();
    expect(screen.getByText("Read 12-director-correction.md")).toBeTruthy();
    expect(screen.getByText("Looked at what is linked to a thing in the map (caused, blocked)")).toBeTruthy();
    expect(screen.getByText("Read the Wiki's index")).toBeTruthy();
    expect(screen.getByText("Used web lookup")).toBeTruthy();
    const visible = [...container.querySelectorAll(".step-words")].map((w) => w.textContent).join(" ");
    expect(visible).not.toContain("{");
    const raw = screen.getByText("Searched the documents for 'postponed'").closest("li")?.querySelector("code");
    expect(raw?.textContent).toBe('search_project {"query":"postponed"}');
  });

  it("asks for an approval and sends the person's answer back", () => {
    const onApprove = vi.fn();
    const onDeny = vi.fn();
    render(
      <StepList
        frames={[{ kind: "approvalNeeded", effect: 7, tool: "web_search", class: "B", words: "Search the web for the lenders' notice?" }]}
        onApprove={onApprove}
        onDeny={onDeny}
      />,
    );
    expect(screen.getByText("Waiting for you: Search the web for the lenders' notice?")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Don't allow" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Allow once" }));
    expect(onApprove).toHaveBeenCalledWith(7);
    expect(onDeny).not.toHaveBeenCalled();
    // Answered, the card keeps its words and loses its buttons (S190).
    expect(screen.getByText("Sent: Search the web for the lenders' notice?")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Allow once" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Don't allow" })).toBeNull();
  });

  it("says it is waiting for the person and brings the card into view, once (S351)", () => {
    const seen = vi.fn();
    const before = Element.prototype.scrollIntoView;
    Element.prototype.scrollIntoView = seen;
    const working: TurnFrame = { kind: "stepStarted", step: 2, words: "Asking before write_file" };
    const ask: TurnFrame = { kind: "approvalNeeded", effect: 7, tool: "write_file", class: "B", words: "Use write_file with notes.md." };
    const { container, rerender } = render(<StepList frames={[working]} onApprove={vi.fn()} onDeny={vi.fn()} />);
    expect(container.querySelector("summary")?.textContent).toBe("Working: Asking before write_file");
    expect(seen).not.toHaveBeenCalled();
    rerender(<StepList frames={[working, ask]} onApprove={vi.fn()} onDeny={vi.fn()} />);
    expect(container.querySelector("summary")?.textContent).toBe("Waiting for you: answer below");
    expect(container.querySelector("li.approval.waiting")).toBeTruthy();
    expect(seen).toHaveBeenCalledTimes(1);
    expect(seen).toHaveBeenCalledWith({ block: "end" });
    // Drawn again with nothing new, the pane is not moved a second time.
    rerender(<StepList frames={[working, ask]} onApprove={vi.fn()} onDeny={vi.fn()} />);
    expect(seen).toHaveBeenCalledTimes(1);
    // Answered, the list no longer says it waits.
    fireEvent.click(screen.getByRole("button", { name: "Allow once" }));
    expect(container.querySelector("summary")?.textContent).toBe("Working: Asking before write_file");
    Element.prototype.scrollIntoView = before;
  });

  it("sends Don't allow, and shows an ask the run has gone on from with no buttons and what was said (S190)", () => {
    const onDeny = vi.fn();
    const ask: TurnFrame = { kind: "approvalNeeded", effect: 7, tool: "write_file", class: "B", words: "Use write_file with notes.md." };
    const { rerender } = render(<StepList frames={[{ kind: "stepStarted", step: 2, words: "Asking before write_file" }, ask]} onApprove={vi.fn()} onDeny={onDeny} />);
    fireEvent.click(screen.getByRole("button", { name: "Don't allow" }));
    expect(onDeny).toHaveBeenCalledWith(7);
    // The run went on: the step says how the ask was answered, and nothing can be pressed.
    rerender(
      <StepList
        frames={[
          { kind: "stepStarted", step: 2, words: "Asking before write_file" },
          ask,
          { kind: "noted", words: "Expired." },
          { kind: "stepStarted", step: 3, words: "Writing the answer" },
        ]}
        onApprove={vi.fn()}
        onDeny={onDeny}
      />,
    );
    expect(screen.getByText("Asked: Use write_file with notes.md.")).toBeTruthy();
    expect(screen.getByText("Expired.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Allow once" })).toBeNull();
  });

  it("shows a file the agent changed as a diff with its hashes, and Undo puts it back (S070)", async () => {
    const change = {
      id: 4,
      path: "notes/plan.md",
      before: "1f2e3d4c5b6a79880011223344556677",
      after: "aabbccddeeff00112233445566778899",
      diff: "--- a/notes/plan.md\n+++ b/notes/plan.md\n@@ -1,2 +1,2 @@\n The opening\n-moved to May.\n+moved to June.\n",
    };
    const onUndo = vi.fn(() => Promise.resolve({ restored: true, words: "Undone: notes/plan.md is as it was before the agent changed it." }));
    const { container } = render(
      <StepList
        frames={[
          { kind: "toolCall", effect: 6, name: "write_file", summary: '{"path":"notes/plan.md"}' },
          { kind: "changed", effect: 6, change },
        ]}
        onUndo={onUndo}
      />,
    );
    expect(screen.getByText("Changed notes/plan.md")).toBeTruthy();
    const diff = screen.getByLabelText("Diff of notes/plan.md");
    expect(diff.textContent).toBe(change.diff);
    expect(diff.querySelector(".diff-removed")?.textContent).toBe("-moved to May.\n");
    expect(diff.querySelector(".diff-added")?.textContent).toBe("+moved to June.\n");
    expect(container.querySelector(".change-hashes")?.textContent).toBe("SHA-256 before: 1f2e3d4c5b6a · after: aabbccddeeff");
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Undo the change to notes/plan.md" })));
    expect(onUndo).toHaveBeenCalledWith(4);
    expect(screen.getByRole("status").textContent).toBe("Undone: notes/plan.md is as it was before the agent changed it.");
    expect(screen.queryByRole("button", { name: "Undo the change to notes/plan.md" })).toBeNull();
  });

  it("says why a change was not undone, and leaves Undo there (S070)", async () => {
    const words = "notes/new.md has changed since the agent wrote it, so it was not undone: undoing would lose what it holds now.";
    const onUndo = vi.fn(() => Promise.resolve({ restored: false, words }));
    render(
      <StepList
        frames={[
          { kind: "changed", effect: 6, change: { id: 5, path: "notes/new.md", after: "aabbccddeeff0011", diff: "--- /dev/null\n+++ b/notes/new.md\n@@ -0,0 +1,1 @@\n+New.\n" } },
          { kind: "changed", effect: 7, change: { id: 6, path: "old.md", before: "0011223344556677", diff: "--- a/old.md\n+++ /dev/null\n@@ -1,1 +0,0 @@\n-Old.\n" } },
        ]}
        onUndo={onUndo}
      />,
    );
    // A file with no hash before was created; one with none after was deleted.
    expect(screen.getByText("Created notes/new.md")).toBeTruthy();
    expect(screen.getByText("Deleted old.md")).toBeTruthy();
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Undo the change to notes/new.md" })));
    expect(onUndo).toHaveBeenCalledWith(5);
    expect(screen.getByRole("status").textContent).toBe(words);
    expect(screen.getByRole("button", { name: "Undo the change to notes/new.md" })).toBeTruthy();
  });

  it("shows a change without Undo where nothing can undo it", () => {
    render(<StepList frames={[{ kind: "changed", effect: 6, change: { id: 5, path: "notes/new.md", after: "aabb", diff: "+New.\n" } }]} />);
    expect(screen.getByText("Created notes/new.md")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Undo the change to notes/new.md" })).toBeNull();
  });

  it("shows a class (c) call as asked in the dialog, with no buttons on its card", () => {
    const onApprove = vi.fn();
    const onDeny = vi.fn();
    const { container } = render(
      <StepList
        frames={[{ kind: "approvalNeeded", effect: 9, tool: "send_message", class: "C", words: "Send the draft to the lender?" }]}
        onApprove={onApprove}
        onDeny={onDeny}
      />,
    );
    expect(screen.getByText("Asked in a dialog: Send the draft to the lender?")).toBeTruthy();
    expect(container.querySelector(".step.approval")?.querySelectorAll("button")).toHaveLength(0);
    expect(screen.queryByRole("button", { name: "Allow" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Don't allow" })).toBeNull();
    expect(onApprove).not.toHaveBeenCalled();
    expect(onDeny).not.toHaveBeenCalled();
  });

  it("delivers a verified answer with two numbered citations and a calm verdict", () => {
    const ev = events();
    render(<Turn turn={{ question, frames: doneFrames, answer: verifiedAnswer }} {...ev} />);
    const answer = screen.getByRole("region", { name: "Answer" });
    expect(within(answer).getByText(/The Director decided to move the opening to June\./)).toBeTruthy();
    expect(within(answer).getByRole("button", { name: "Source 1: Board minutes, 14 March.md" }).textContent).toBe("[1]");
    expect(within(answer).getByRole("button", { name: "Source 2: Email from the Director, 14 March.eml" }).textContent).toBe("[2]");
    expect(within(answer).getByText("Sources checked: 2 of 2 backed")).toBeTruthy();
    expect(within(answer).queryByText("not backed")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
    // Folded once done: in the turn, and again under "How this answer was made".
    expect(screen.getAllByText("3 steps · Done")).toHaveLength(2);
    fireEvent.click(within(answer).getByRole("button", { name: /Source 2/ }));
    expect(ev.onOpenCitation).toHaveBeenCalledWith(verifiedAnswer.claims[1].citations[0]);
  });

  it("shows a claim whose check was not finished as not confirmed, never as not backed", () => {
    const why = "Not checked against its sources: the check was stopped.";
    const open = { ...verifiedAnswer, claims: [verifiedAnswer.claims[0], { ...verifiedAnswer.claims[1], open: why }] };
    render(<Turn turn={{ question, frames: doneFrames, answer: open }} {...events()} />);
    const answer = screen.getByRole("region", { name: "Answer" });
    expect(within(answer).getByText("not confirmed").getAttribute("title")).toBe(why);
    expect(within(answer).queryByText("not backed")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("shows an unbacked claim as a caveat, never as clean, and offers to read it in full", () => {
    const ev = events();
    render(<Turn turn={{ question, frames: doneFrames, answer: caveatAnswer }} {...ev} />);
    const answer = screen.getByRole("region", { name: "Answer" });
    expect(within(answer).getByText("not backed")).toBeTruthy();
    const alert = within(answer).getByRole("alert");
    expect(alert.textContent).toContain("1 statement isn't backed by what it read. Don't rely on it.");
    expect(alert.textContent).toContain("The new opening date rests on a note that was only searched, never read in full.");
    expect(within(answer).getByText("Sources checked: 1 of 2 backed")).toBeTruthy();
    fireEvent.click(within(alert).getByRole("button", { name: "Ask again with that read in full" }));
    expect(ev.onAskAgainInFull).toHaveBeenCalledTimes(1);
  });

  it("shows a reference the core could not verify as not verified, beside its claim and in its words (S083)", () => {
    const ev = events();
    const words = 'Reference not verified: "Tarn et al. (2019)": it gives no title or DOI to look up.';
    const answer = {
      ...verifiedAnswer,
      claims: [{ ...verifiedAnswer.claims[0], unverifiedReferences: [words] }, verifiedAnswer.claims[1]],
    };
    render(<Turn turn={{ question, frames: doneFrames, answer }} {...ev} />);
    const region = screen.getByRole("region", { name: "Answer" });
    const tags = within(region).getAllByText("Reference not verified");
    expect(tags).toHaveLength(1);
    expect(tags[0].closest(".claim")?.textContent).toContain(verifiedAnswer.claims[0].text);
    const list = within(region).getByLabelText("References not verified");
    expect(list.textContent).toContain("1 reference could not be verified.");
    expect(within(list).getByText(words)).toBeTruthy();
    // The verdict on the sources stands as it was: a reference is checked beside it, never folded into it.
    expect(within(region).getByText("Sources checked: 2 of 2 backed")).toBeTruthy();
  });

  it("shows the core's headline, with a tick only when it says so (S249)", () => {
    const marked = { ...verifiedAnswer, headline: { mark: "cross" as const, words: "Sources checked: 1 of 2 claims stated by their sources, 1 marked" } };
    const { rerender } = render(<Turn turn={{ question, frames: doneFrames, answer: marked }} {...events()} />);
    const foot = () => within(screen.getByRole("region", { name: "Answer" }));
    const line = foot().getByText("Sources checked: 1 of 2 claims stated by their sources, 1 marked").closest("p");
    expect(line?.className).toBe("verdict failed");
    expect(line?.textContent).toContain("✗");
    expect(line?.textContent).not.toContain("✓");
    expect(screen.getByRole("region", { name: "Answer" }).textContent).not.toContain("2 of 2 backed");
    const cited = { ...verifiedAnswer, headline: { mark: "none" as const, words: "Sources cited: 2 claims cite a passage the run was shown; not checked fact by fact" } };
    rerender(<Turn turn={{ question, frames: doneFrames, answer: cited }} {...events()} />);
    const plain = foot().getByText(/not checked fact by fact$/).closest("p");
    expect(plain?.className).toBe("verdict unchecked");
    expect(plain?.textContent).not.toMatch(/[✓✗]/);
    const stated = { ...verifiedAnswer, headline: { mark: "tick" as const, words: "Sources checked: 2 of 2 claims stated by their sources" } };
    rerender(<Turn turn={{ question, frames: doneFrames, answer: stated }} {...events()} />);
    expect(foot().getByText("Sources checked: 2 of 2 claims stated by their sources").closest("p")?.textContent).toContain("✓");
  });

  it("names the citation check as cited in the steps, and shows the fact-by-fact check in the foot's own words (S356)", () => {
    // What the look found: the steps said ten of ten backed over a foot that marked two.
    const frames: TurnFrame[] = [
      { kind: "stepStarted", step: 1, words: "Writing the answer", role: "planner" },
      { kind: "verified", verification: { verified: false, supported: 9, unsupported: 1 } },
      { kind: "stepStarted", step: 2, words: "Repairing the claims nothing backed", role: "planner" },
      { kind: "verified", verification: { verified: true, supported: 10, unsupported: 0 } },
      { kind: "outcome", ending: "delivered", words: "answered with 10 sources" },
    ];
    const words = "Sources checked: 8 of 10 claims stated by their sources, 2 marked";
    const answer = { ...verifiedAnswer, made: null, headline: { mark: "cross" as const, words } };
    const { container } = render(<Turn turn={{ question, frames, answer }} {...events()} />);
    // The turn's own list: the same steps are listed again under "How this answer was made".
    const rows = [...container.querySelector(".step-rows")!.children];
    expect(rows.map((li) => li.textContent)).toEqual([
      expect.stringContaining("Writing the answer"),
      "Sources cited: 9 of 10 claims cite a passage the run was shown",
      expect.stringContaining("Repairing"),
      "Sources cited: 10 of 10 claims cite a passage the run was shown",
      words,
      expect.stringContaining("answered with 10 sources"),
    ]);
    // The foot's line in the steps is marked as the foot marks it, and nothing in the turn says "backed" of a count.
    expect(rows[4]?.className).toBe("step verified failed");
    expect(within(screen.getByRole("region", { name: "Answer" })).getByText(words)).toBeTruthy();
    expect(container.textContent).not.toMatch(/\d backed|Sources checked: 10 of 10/);
  });

  it("says in the steps, as the foot does, that the claims were not checked fact by fact (S356)", () => {
    const frames: TurnFrame[] = [
      { kind: "stepStarted", step: 1, words: "Writing the answer", role: "planner" },
      { kind: "verified", verification: { verified: true, supported: 1, unsupported: 0 } },
      { kind: "outcome", ending: "delivered", words: "answered with 1 source" },
    ];
    const words = "Sources cited: 1 claim cites a passage the run was shown; not checked fact by fact";
    const answer = { ...verifiedAnswer, made: null, headline: { mark: "none" as const, words } };
    const { container, rerender } = render(<Turn turn={{ question, frames, answer }} {...events()} />);
    const rows = () => [...container.querySelector(".step-rows")!.children];
    const steps = () => rows().map((li) => li.textContent);
    // The foot's line stands in the citation check's place: the same count is never listed twice.
    expect(steps().slice(1)).toEqual([words, expect.stringContaining("answered with 1 source")]);
    expect(rows()[1]?.className).toBe("step verified");
    // Until the answer is there, the step is the citation check alone, counted for one claim.
    rerender(<Turn turn={{ question, frames, answer: null }} {...events()} />);
    expect(steps()[1]).toBe("Sources cited: 1 of 1 claim cites a passage the run was shown");
    // The steps listed under "How this answer was made" say the same.
    rerender(<Turn turn={{ question, frames, answer: { ...answer, made: verifiedAnswer.made } }} {...events()} />);
    expect([...container.querySelectorAll(".how-made .step-rows > li")].map((li) => li.textContent)).toContain(words);
    expect(container.textContent).not.toContain("1 of 1 claim cites");
  });

  it("shows no reference mark on an answer whose claims carry none", () => {
    render(<Turn turn={{ question, frames: doneFrames, answer: verifiedAnswer }} {...events()} />);
    const region = screen.getByRole("region", { name: "Answer" });
    expect(within(region).queryByText("Reference not verified")).toBeNull();
    expect(within(region).queryByLabelText("References not verified")).toBeNull();
  });
});

describe("a step's lookups in plain words (S251)", () => {
  const frames: TurnFrame[] = [
    { kind: "stepStarted", step: 2, words: "Looking up 4 things" },
    { kind: "toolCall", effect: 11, name: "search_project", summary: '{"query":"delivery risks"}' },
    { kind: "toolCall", effect: 12, name: "causal_paths", summary: '{"from":"furnace failure","to":"opening date change"}' },
    { kind: "toolCall", effect: 13, name: "evidence", summary: '{"of":["ev_10","ev_83","ev_90"]}' },
    { kind: "toolCall", effect: 14, name: "evidence", summary: '{"of":["ev_1","ev_2","ev_3","ev_4","ev_5","ev_6","ev_7","ev_8","ev_9","ev_10","ev_11","ev_12","ev_13","ev_14","ev_…' },
    { kind: "toolFailed", effect: 12, why: 'nothing in the map is called "opening date change"' },
    { kind: "stepStarted", step: 3, words: "Looking once more for one thing" },
    { kind: "toolCall", effect: 21, name: "neighbourhood", summary: '{"node":"N3"}' },
  ];

  it("says a failed lookup on its own row, once, with no tool name or arguments", () => {
    const { container } = render(<StepList frames={frames} />);
    const failed = screen.getByText(`Couldn't trace what led from furnace failure to opening date change: nothing in the map is called "opening date change"`);
    expect(failed.closest("li")?.className).toBe("step tool failed");
    // It is never also shown as done, and the step's count matches the rows under it.
    expect(screen.queryByText("Traced what led from furnace failure to opening date change")).toBeNull();
    expect(container.querySelectorAll("li.step.tool")).toHaveLength(5);
    const shown = [...container.querySelectorAll(".step-words")].map((e) => e.textContent ?? "").join("\n");
    expect(shown).not.toContain("causal_paths");
    expect(shown).not.toContain("{");
  });

  it("shows no handle: quotes are counted, and a place named by its handle is a thing in the map", () => {
    const { container } = render(<StepList frames={frames} />);
    expect(screen.getByText("Checked the evidence for 3 quotes")).toBeTruthy();
    // Arguments cut to fit the row are left out, never shown raw.
    expect(screen.getByText("Checked the evidence")).toBeTruthy();
    expect(screen.getByText("Looked at what is linked to a thing in the map")).toBeTruthy();
    const shown = [...container.querySelectorAll(".step-words")].map((e) => e.textContent ?? "").join("\n");
    expect(shown).not.toMatch(/\bev_\d|\bN3\b/);
    expect(screen.getByText("Looking once more for one thing")).toBeTruthy();
  });
});

describe("how this answer was made", () => {
  it("lists the checks, the sources per claim and what was read", () => {
    render(
      <HowMade answer={verifiedAnswer} frames={doneFrames} onOpenCitation={vi.fn()} onAskAgainInFull={vi.fn()} />,
    );
    expect(screen.getByText("How this answer was made")).toBeTruthy();
    expect(screen.getByText("4 passed, 0 failed")).toBeTruthy();
    expect(screen.getAllByText("Sources", { selector: ".check-name" })).toHaveLength(1);
    expect(screen.getByText("All 2 statements are backed by what it read.")).toBeTruthy();
    expect(screen.getByText("Files it opened")).toBeTruthy();
    expect(screen.getByText("Nothing Private left this computer.")).toBeTruthy();
    expect(screen.getByText("[1] Board minutes, 14 March.md, the cited passage")).toBeTruthy();
    expect(screen.getByText("the insurer could not confirm cover for the loaned works before the opening")).toBeTruthy();
    expect(screen.getAllByText("Checked")).toHaveLength(2);
    expect(screen.getByText("Read in full")).toBeTruthy();
    expect(screen.getByText("Board minutes, 14 March.md, Email from the Director, 14 March.eml")).toBeTruthy();
    expect(screen.getByText("Searched only")).toBeTruthy();
    expect(screen.getByText("planner · qwen3.8:27b on studio.local:11434")).toBeTruthy();
    expect(screen.getByText("Harness 3f9a12c")).toBeTruthy();
    // The settings it ran with, the lines the core and `harness` say (S401), each as it came.
    expect(screen.getByText("Settings it ran with")).toBeTruthy();
    expect([...document.querySelectorAll(".ran-with > li")].map((li) => li.textContent)).toEqual(made.ranWith);
    // How far the folder was read (S446): the core's lines, as they are.
    expect(screen.getByText("How far the folder is read")).toBeTruthy();
    expect([...document.querySelectorAll(".coverage > li")].map((li) => li.textContent)).toEqual(made.coverage);
  });

  it("shows a failed source as failed, never as checked", () => {
    const onAsk = vi.fn();
    render(<HowMade answer={caveatAnswer} frames={doneFrames} onOpenCitation={vi.fn()} onAskAgainInFull={onAsk} />);
    expect(screen.getByText("3 passed, 1 failed")).toBeTruthy();
    expect(screen.getByText("1 of 2 statements are backed by what it read. 1 isn't: see below.")).toBeTruthy();
    const failed = screen.getByText("The new opening date is 21 June.").closest("li");
    expect(failed?.textContent).toContain("Failed: not backed by what it read");
    expect(failed?.textContent).not.toContain("Checked");
    expect(screen.getAllByText("Checked")).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: "Ask again with that read in full" }));
    expect(onAsk).toHaveBeenCalledTimes(1);
  });

  it("says an unchecked result was not source-checked once, and lists no check of its sources as failed (S250)", () => {
    const edit = {
      ...verifiedAnswer,
      claims: [],
      written: { title: "", sections: [{ heading: "", paragraphs: ["The opening moved to May."], runs: [] }], done: "", files: [], changes: [], acted: false, label: "Not source-checked" },
      verification: { verified: false, supported: 0, unsupported: 0 },
      made: {
        ...verifiedAnswer.made!,
        checks: [],
        reading: { words: "Written from the open file alone: nothing in the project was read.", inFull: [], inParts: [], searchedOnly: [], notRead: [] },
      },
    };
    const ended: TurnFrame[] = [
      { kind: "stepStarted", step: 1, words: "Writing the answer", role: "drafter" },
      { kind: "outcome", ending: "delivered", words: "Done. Not source-checked." },
    ];
    const { container } = render(<HowMade answer={edit} frames={ended} onOpenCitation={vi.fn()} onAskAgainInFull={vi.fn()} />);
    const text = container.textContent ?? "";
    expect(text.match(/Not source-checked: it is delivered as written/g)).toHaveLength(1);
    expect(text).not.toContain("failed");
    expect(text).not.toContain("supported");
    expect(screen.queryByText("Sources", { selector: ".check-name" })).toBeNull();
    expect(screen.queryByRole("heading", { name: "Sources" })).toBeNull();
    expect(screen.getByText("Written from the open file alone: nothing in the project was read.")).toBeTruthy();
    expect(screen.queryByText("Read in full")).toBeNull();
    // The last line is the core's sentence, said once.
    expect(screen.getByText("Done. Not source-checked.")).toBeTruthy();
    expect(text).not.toContain("Done: Done");
  });

  it("says so when the app has not reported what it read or who answered, checking the sources itself", () => {
    render(<HowMade answer={{ ...verifiedAnswer, made: null }} frames={[]} onOpenCitation={vi.fn()} onAskAgainInFull={vi.fn()} />);
    expect(screen.getByText("1 passed, 0 failed")).toBeTruthy();
    expect(screen.getAllByText("Sources", { selector: ".check-name" })).toHaveLength(1);
    expect(screen.getByText("The app has not said what it read for this answer.")).toBeTruthy();
    expect(screen.getByText("The app has not said who answered.")).toBeTruthy();
    expect(screen.getByText("The app has not said what settings this answer ran with.")).toBeTruthy();
  });
});

describe("a step that read a Wiki page opens it (S062)", () => {
  it("offers the page a codex step read, by its path, and only that step", () => {
    const onOpenCodexPage = vi.fn();
    const frames: TurnFrame[] = [
      { kind: "stepStarted", step: 1, words: "Looking into it", role: "planner" },
      { kind: "toolCall", effect: 1, name: "codex", summary: '{"op":"page","path":"entities/the-director.md"}' },
      { kind: "toolCall", effect: 1, name: "codex", summary: '{"op":"search","query":"opening"}' },
      { kind: "toolCall", effect: 1, name: "read_document", summary: '{"path":"memo.md"}' },
    ];
    render(
      <Thread
        turns={[{ question: "Who moved the opening?", frames, answer: null }]}
        onOpenCitation={vi.fn()}
        onAskAgainInFull={vi.fn()}
        onApprove={vi.fn()}
        onDeny={vi.fn()}
        onOpenCodexPage={onOpenCodexPage}
      />,
    );
    const open = screen.getAllByRole("button", { name: /^Open the Wiki page/ });
    expect(open).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: "Open the Wiki page entities/the-director.md" }));
    expect(onOpenCodexPage).toHaveBeenCalledWith("entities/the-director.md");
  });

  it("offers nothing where nothing opens it", () => {
    render(<StepList frames={[{ kind: "toolCall", effect: 1, name: "codex", summary: '{"op":"page","path":"overview.md"}' }]} />);
    expect(screen.queryByRole("button", { name: /Open the Wiki page/ })).toBeNull();
  });
});

describe("a change to files that needed no question (S353)", () => {
  const change = {
    id: 4,
    path: "notes/plan.md",
    before: "1f2e3d4c5b6a79880011223344556677",
    after: "aabbccddeeff00112233445566778899",
    diff: "--- a/notes/plan.md\n+++ b/notes/plan.md\n@@ -1,2 +1,2 @@\n The opening\n-moved to May.\n+moved to June.\n",
  };
  const frames: TurnFrame[] = [
    { kind: "approvalNeeded", effect: 5, tool: "change_file", class: "C", words: 'Use change_file with {"path":"notes/plan.md"}.' },
    { kind: "notAsked", effect: 5, words: "No question needed: you named the file in your request" },
    { kind: "toolCall", effect: 6, name: "change_file", summary: '{"path":"notes/plan.md"}' },
    { kind: "changed", effect: 6, change },
  ];

  it("shows no question and no buttons on its row, and says why", () => {
    render(<StepList frames={frames} onApprove={vi.fn()} onDeny={vi.fn()} />);
    expect(screen.getByText("No question needed: you named the file in your request.")).toBeTruthy();
    expect(screen.queryByText(/Asked in a dialog/)).toBeNull();
    expect(screen.queryByRole("button", { name: "Allow once" })).toBeNull();
  });

  it("says a change that was blocked was not asked, never that it was", () => {
    render(
      <StepList
        frames={[
          { kind: "approvalNeeded", effect: 8, tool: "write_file", class: "C", words: 'Use write_file with {"path":"notes/other.md"}.' },
          { kind: "notAsked", effect: 8, words: "Not asked: a new file was not allowed earlier in this task, and another is not asked for" },
        ]}
      />,
    );
    expect(screen.getByText("Not asked: a new file was not allowed earlier in this task, and another is not asked for.")).toBeTruthy();
    expect(screen.queryByText(/Asked in a dialog/)).toBeNull();
  });

  it("is shown under the answer with what changed unfolded, and is undone from there", async () => {
    const onUndo = vi.fn(() => Promise.resolve({ restored: true, words: "Undone: notes/plan.md is as it was before the agent changed it." }));
    render(<ChangedFiles frames={frames} onUndo={onUndo} />);
    const files = screen.getByRole("region", { name: "Files changed" });
    expect(within(files).getByText("Changed notes/plan.md")).toBeTruthy();
    expect((files.querySelector("details") as HTMLDetailsElement).open).toBe(true);
    expect(within(files).getByLabelText("Diff of notes/plan.md").querySelector(".diff-added")?.textContent).toBe("+moved to June.\n");
    await act(async () => fireEvent.click(within(files).getByRole("button", { name: "Undo the change to notes/plan.md" })));
    expect(onUndo).toHaveBeenCalledWith(4);
    // A turn that changed no file shows nothing here.
    const { container } = render(<ChangedFiles frames={[frames[0]!]} />);
    expect(container.textContent).toBe("");
  });

  it("is in the turn, between the answer and how it was made", () => {
    render(<Turn turn={{ question, frames: [...doneFrames, ...frames], answer: verifiedAnswer }} {...events()} undoChange={vi.fn()} />);
    const files = screen.getByRole("region", { name: "Files changed" });
    const answer = screen.getByRole("region", { name: "Answer" });
    expect(answer.compareDocumentPosition(files) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });
});
