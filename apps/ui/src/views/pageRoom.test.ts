import { describe, expect, it } from "vitest";
import { PAGE_LEAST, foldsProject } from "./pageRoom";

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
