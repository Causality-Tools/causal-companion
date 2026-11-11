import type { CitationView, ClaimView } from "../bindings";

/** The number the first citation of each claim shows: citations are numbered in order across the answer. */
export function firstNumbers(claims: ClaimView[]): number[] {
  return claims.map((_, i) => claims.slice(0, i).reduce((n, c) => n + c.citations.length, 0) + 1);
}

/** A citation's place in plain words, as the core names it (a PDF's page, a workbook's cell, the section it sits
 * under), never by characters (S164); saying when the support check found it (ADR 0076). */
export function spanWords(c: CitationView): string {
  return `${c.place ?? "the cited passage"}${c.found ? ", found by the support check" : ""}`;
}

/** The number a citation shows: the core's, which keeps one number per span across claims, else the fallback. */
export function citeNumber(c: CitationView, fallback: number): number {
  return c.number ?? fallback;
}

/** A citation's document as the person knows it: its title, else its id. */
export function citeName(c: CitationView): string {
  return c.title ?? c.doc;
}

/**
 * Where a citation's document has its source page in the Codex (S062): this project's page, or the project it
 * came from when it is of a project this one draws on, which the core names in the id as `<project>/<doc>`.
 */
export function sourcePage(c: CitationView): { path: string } | { project: string } {
  const at = c.doc.indexOf("/");
  return at < 0 ? { path: `documents/${c.doc}/source.md` } : { project: c.doc.slice(0, at) };
}
