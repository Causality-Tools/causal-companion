import type { CitationView, ClaimView } from "../bindings";

/** The number the first citation of each claim shows: citations are numbered in order across the answer. */
export function firstNumbers(claims: ClaimView[]): number[] {
  return claims.map((_, i) => claims.slice(0, i).reduce((n, c) => n + c.citations.length, 0) + 1);
}

/** A citation's span in plain words. */
export function spanWords(c: CitationView): string {
  return `characters ${c.start} to ${c.end}`;
}
