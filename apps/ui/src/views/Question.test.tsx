import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { QuestionAsked } from "../bindings";

let tell: ((e: { payload: QuestionAsked }) => void) | null = null;

vi.mock("../bindings", () => ({
  commands: {
    questionsWaiting: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    answerQuestion: vi.fn(() => Promise.resolve({ status: "ok", data: true })),
  },
  events: {
    questionAsked: {
      listen: vi.fn((cb: (e: { payload: QuestionAsked }) => void) => {
        tell = cb;
        return Promise.resolve(() => undefined);
      }),
    },
  },
}));

import { commands } from "../bindings";
import { QuestionTakeover } from "./Question";

const deletion: QuestionAsked = {
  id: 7,
  title: "Delete Demo?",
  words: "Its file and everything mapped from it go.",
  choices: [
    { key: "Cancel", words: "Cancel", kind: "plain" },
    { key: "Delete", words: "Delete", kind: "danger" },
  ],
  cancel: "Cancel",
};

describe("a question the app asks, as a takeover in the window (S278)", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    tell = null;
  });

  it("shows nothing until a question is asked, then takes over until it is answered with one of its choices", async () => {
    render(<QuestionTakeover />);
    await waitFor(() => expect(tell).not.toBeNull());
    expect(screen.queryByRole("alertdialog")).toBeNull();
    act(() => tell?.({ payload: deletion }));
    const asked = screen.getByRole("alertdialog", { name: "Delete Demo?" });
    expect(asked.getAttribute("aria-modal")).toBe("true");
    expect(screen.getByText("Its file and everything mapped from it go.")).toBeTruthy();
    // The choice that changes nothing has the keyboard, so Return never deletes by accident.
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Cancel" }));
    fireEvent.click(screen.getByRole("button", { name: "Delete" }));
    expect(commands.answerQuestion).toHaveBeenCalledWith(7, "Delete");
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  it("gives the choice that changes nothing on Escape", async () => {
    render(<QuestionTakeover />);
    await waitFor(() => expect(tell).not.toBeNull());
    act(() => tell?.({ payload: deletion }));
    fireEvent.keyDown(window, { key: "Escape" });
    expect(commands.answerQuestion).toHaveBeenCalledWith(7, "Cancel");
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  it("shows a question asked before the window was listening, and the next one after it is answered", async () => {
    vi.mocked(commands.questionsWaiting).mockResolvedValueOnce({ status: "ok", data: [deletion] });
    render(<QuestionTakeover />);
    expect(await screen.findByRole("alertdialog", { name: "Delete Demo?" })).toBeTruthy();
    act(() => tell?.({ payload: { ...deletion, id: 8, title: "Save changes to Plan.docx?" } }));
    // The same question told twice is one question.
    act(() => tell?.({ payload: deletion }));
    expect(screen.getByText("1 more to answer after this.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.getByRole("alertdialog", { name: "Save changes to Plan.docx?" })).toBeTruthy();
  });
});
