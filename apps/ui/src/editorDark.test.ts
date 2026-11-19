// S303: in dark the Word editor's toolbar icons are at least 3:1 against their ground, from the fork's own theme
// tokens. The icons are `text-muted-foreground` (and `--doc-text-muted`) on the toolbar's `--muted` ground, which
// is `--doc-bg-input`; a pointed button sits on `--doc-bg-hover`. Read from the stylesheet the window ships.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// By a name held in a constant: Vite rewrites a literal `new URL(…, import.meta.url)` into an address it serves.
const SHEET = "../node_modules/@docx-editor.dev/core/dist/editor.css";
const css = readFileSync(new URL(SHEET, import.meta.url), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
const start = css.indexOf(".docx-editor.dark,");
const dark = css.slice(start, css.indexOf("}", start));
const token = (name: string) => {
  const found = new RegExp(`${name}:\\s*([^;]+);`).exec(dark);
  if (!found) throw new Error(`${name} is not in the editor's dark theme`);
  return found[1].trim();
};
/** An HSL triple as shadcn writes it (`0 0% 63%`), or a hex colour, as red, green and blue from 0 to 1. */
function rgb(value: string): [number, number, number] {
  if (value.startsWith("#")) {
    const hex = value.length === 4 ? [...value.slice(1)].map((c) => c + c).join("") : value.slice(1);
    return [0, 2, 4].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255) as [number, number, number];
  }
  const [h, s, l] = value.split(/\s+/).map((v) => parseFloat(v));
  const a = (s / 100) * Math.min(l / 100, 1 - l / 100);
  const f = (n: number) => {
    const k = (n + h / 30) % 12;
    return l / 100 - a * Math.max(-1, Math.min(k - 3, 9 - k, 1));
  };
  return [f(0), f(8), f(4)];
}
const luminance = (c: [number, number, number]) => {
  const [r, g, b] = c.map((v) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
const contrast = (a: string, b: string) => {
  const [x, y] = [luminance(rgb(a)), luminance(rgb(b))].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
};

describe("the Word editor's toolbar in dark (S303)", () => {
  it("draws its icons at least 3:1 against the toolbar and against a pointed button", () => {
    for (const icon of [token("--muted-foreground"), token("--doc-text-muted")]) {
      for (const ground of [token("--muted"), token("--doc-bg-input"), token("--doc-bg-hover"), token("--doc-surface")]) {
        expect(contrast(icon, ground)).toBeGreaterThanOrEqual(3);
      }
    }
    // As measured in the built look on 19 November: #a0a0a0 on #333333.
    expect(contrast("#a0a0a0", "#333333")).toBeCloseTo(4.8, 1);
  });
});
