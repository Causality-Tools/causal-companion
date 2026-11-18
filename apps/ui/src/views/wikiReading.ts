import type { CodexBlock, CodexPageView } from "../bindings";

/**
 * What of a kept Wiki page the build view's panel reads out (round 2's look): the page's prose, not its machinery.
 * The page's own title heading is left out (the panel names the page above it), and so is the paragraph that
 * opens a page under its title, the same note on every page. Where the page has a section of prose (a heading
 * followed by a paragraph, as its overview or digest), the reading is that section's heading and paragraphs alone;
 * the lists of evidence, links and counts that follow stay in the Wiki, whole. A page with no such section is read
 * as it stands. Shown `whole` (the person's own page), only the title heading is left out.
 */
export function readingOf(page: Pick<CodexPageView, "title" | "blocks">, whole = false): CodexBlock[] {
  let blocks = page.blocks ?? [];
  const first = blocks[0];
  if (first?.kind === "heading" && first.text.trim() === page.title.trim()) {
    blocks = blocks.slice(1);
    if (!whole && blocks[0]?.kind === "paragraph" && blocks.some((b) => b.kind === "heading")) blocks = blocks.slice(1);
  }
  if (whole) return blocks;
  const at = blocks.findIndex((b, i) => b.kind === "heading" && blocks[i + 1]?.kind === "paragraph");
  if (at < 0) return blocks;
  let end = at + 1;
  while (blocks[end]?.kind === "paragraph") end += 1;
  return blocks.slice(at, end);
}

/** A run of the Wiki's citation marks, `[c1.1]` or `[e2, e5]`, with the space before it. */
const CITED = /\s*\[[a-z]{1,3}\d+(?:\.\d+)*(?:,\s*[a-z]{1,3}\d+(?:\.\d+)*)*\]/g;

/** Text as the panel reads it: the citation marks, which only the Wiki's own view can follow, left out. */
export function unCited(text: string): string {
  return text.replace(CITED, "");
}
