// S304: every filled accent button takes its text colour from the theme, at least 4.5:1 in light and in dark.
// Read from the window's own stylesheet: each rule that fills a control with the accent names `--on-accent`.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// By a name held in a constant: Vite rewrites a literal `new URL(…, import.meta.url)` into an address it serves.
const SHEET = "./app.css";
const css = readFileSync(new URL(SHEET, import.meta.url), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
const block = (selector: string) => {
  const start = css.indexOf(`${selector} {`);
  if (start < 0) throw new Error(`${selector} is not in app.css`);
  return css.slice(start, css.indexOf("}", start));
};
const token = (selector: string, name: string) => {
  const found = new RegExp(`${name}:\\s*([^;]+);`).exec(block(selector));
  if (!found) throw new Error(`${name} is not set by ${selector}`);
  return found[1].trim();
};
const rgb = (hex: string) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255);
const luminance = (hex: string) => {
  const [r, g, b] = rgb(hex).map((v) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
const contrast = (a: string, b: string) => {
  const [x, y] = [luminance(a), luminance(b)].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
};

describe("text on a filled accent button (S304)", () => {
  it("is at least 4.5:1 against the accent in light and in dark", () => {
    for (const theme of [".window", '.window[data-theme="dark"]']) {
      expect(contrast(token(theme, "--on-accent"), token(theme, "--accent"))).toBeGreaterThanOrEqual(4.5);
    }
  });

  it("is the theme's own on every rule that fills a control with the accent", () => {
    const rules = [...css.matchAll(/([^{}]+)\{([^}]*)\}/g)].filter(([, , body]) => /background:\s*var\(--accent\)/.test(body) && /(^|[;\s])color:/.test(body));
    expect(rules.length).toBeGreaterThanOrEqual(5);
    for (const [, selector, body] of rules) {
      expect(/(^|[;\s])color:\s*var\(--on-accent/.test(body), selector.trim()).toBe(true);
    }
  });
});
