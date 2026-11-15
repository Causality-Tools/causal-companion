import { describe, expect, it } from "vitest";
import { PAGE_LEAST, WINDOW_NARROW, foldsProject, needsRoom, showsProject } from "./pageRoom";

describe("the page's room beside its margins (S252)", () => {
  it("folds the project pane when the page is under its least width with the pane open", () => {
    expect(PAGE_LEAST).toBe(600);
    expect(foldsProject(397, true, false)).toBe(true);
    expect(foldsProject(599, true, false)).toBe(true);
  });

  it("leaves the pane when the page has room, when the pane is already folded, or before the page is laid out", () => {
    expect(foldsProject(600, true, false)).toBe(false);
    expect(foldsProject(397, false, false)).toBe(false);
    expect(foldsProject(0, true, false)).toBe(false);
  });

  it("leaves a pane the person opened themselves, however narrow the page", () => {
    expect(foldsProject(397, true, true)).toBe(false);
  });
});

describe("the project pane folds itself when the page needs the room (S270)", () => {
  it("needs the room when a margin shows beside the page or the window is narrow", () => {
    expect(WINDOW_NARROW).toBe(1200);
    expect(needsRoom(true, 1280)).toBe(true);
    expect(needsRoom(false, 1100)).toBe(true);
    expect(needsRoom(false, 1199)).toBe(true);
    expect(needsRoom(false, 1200)).toBe(false);
    expect(needsRoom(false, 1280)).toBe(false);
    // Before the window is measured nothing folds.
    expect(needsRoom(false, 0)).toBe(false);
  });

  it("draws the pane when there is room, folds it when there is not, and leaves one the person opened", () => {
    expect(showsProject(true, false, false)).toBe(true);
    expect(showsProject(true, true, false)).toBe(false);
    expect(showsProject(true, true, true)).toBe(true);
    // A pane the person folded stays folded, room or not.
    expect(showsProject(false, false, false)).toBe(false);
    expect(showsProject(false, true, true)).toBe(false);
  });
});
