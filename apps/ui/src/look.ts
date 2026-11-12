/**
 * The window's end of the look line (S236): in a development run only, a step sent through the dev server
 * runs here as the body of an async function, and what it gives goes back as JSON. A release build has no
 * `import.meta.hot`, so none of this is in it.
 */
export function listenForLooks() {
  const hot = import.meta.hot;
  if (!hot) return;
  hot.on("look:step", async ({ id, js }: { id: number; js: string }) => {
    try {
      const run = new Function(`return (async () => {\n${js}\n})();`) as () => Promise<unknown>;
      const value = await run();
      hot.send("look:result", { id, ok: true, value: plain(value) });
    } catch (e) {
      hot.send("look:result", { id, ok: false, error: e instanceof Error ? `${e.name}: ${e.message}` : String(e) });
    }
  });
}

/** A value as JSON can carry it: an element by its tag and text, anything else as JSON, or its string. */
function plain(value: unknown): unknown {
  if (value === undefined) return null;
  if (value instanceof Element) return { element: value.tagName.toLowerCase(), text: value.textContent?.slice(0, 200) ?? "" };
  try {
    return JSON.parse(JSON.stringify(value));
  } catch {
    return String(value);
  }
}
