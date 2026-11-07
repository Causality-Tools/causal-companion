import type { CitationView, ClaimView } from "../bindings";

/** The number the first citation of each claim shows: citations are numbered in order across the answer. */
export function firstNumbers(claims: ClaimView[]): number[] {
  return claims.map((_, i) => claims.slice(0, i).reduce((n, c) => n + c.citations.length, 0) + 1);
}

/** A citation's span in plain words: its place as the core names it (a workbook's cell, a PDF's page), else
 * its characters; saying when the support check found it (ADR 0076). */
export function spanWords(c: CitationView): string {
  return `${c.place ?? `characters ${c.start} to ${c.end}`}${c.found ? ", found by the support check" : ""}`;
}

/** The number a citation shows: the core's, which keeps one number per span across claims, else the fallback. */
export function citeNumber(c: CitationView, fallback: number): number {
  return c.number ?? fallback;
}

/** A citation's document as the person knows it: its title, else its id. */
export function citeName(c: CitationView): string {
  return c.title ?? c.doc;
}
