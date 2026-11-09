import type { CodexBlock, CodexPageView, CodexTree } from "../bindings";

export type CodexViewProps = {
  tree: CodexTree;
  /** The open page, or null to show the tree. */
  page: CodexPageView | null;
  onOpenPage: (path: string) => void;
  onBack: () => void;
};

/** The Codex as a wiki: its folders and pages, or one page to read. Pages are written by runs, never here. */
export function CodexView({ tree, page, onOpenPage, onBack }: CodexViewProps) {
  if (page) return <CodexPage page={page} onBack={onBack} />;
  const folders = tree.folders.filter((f) => f.pages.length > 0);
  if (folders.length === 0) return <p className="empty side-empty">No Codex pages yet</p>;
  return (
    <nav className="codex" aria-label="Codex">
      {folders.map((f) => (
        <section key={f.name} className="codex-folder" aria-label={f.name}>
          <h3>{f.name}</h3>
          <ul>
            {f.pages.map((p) => (
              <li key={p.path}>
                <button type="button" className="codex-entry" onClick={() => onOpenPage(p.path)}>
                  {p.title}
                </button>
                {p.stale ? <span className="tag">out of date</span> : null}
              </li>
            ))}
          </ul>
        </section>
      ))}
    </nav>
  );
}

type Group = { kind: "list"; items: string[] } | { kind: "block"; block: CodexBlock };

/** Folds runs of list items into one list; every other block stands alone. */
function groups(blocks: CodexBlock[]): Group[] {
  const out: Group[] = [];
  blocks.forEach((b) => {
    const last = out[out.length - 1];
    if (b.kind === "listItem" && last?.kind === "list") last.items.push(b.text);
    else if (b.kind === "listItem") out.push({ kind: "list", items: [b.text] });
    else out.push({ kind: "block", block: b });
  });
  return out;
}

/** An ISO 8601 date and time as "2026-11-04 23:10", the same on every clock and locale. */
function when(iso: string): string {
  return iso.replace("T", " ").slice(0, 16);
}

function Block({ block }: { block: CodexBlock }) {
  switch (block.kind) {
    case "heading":
      // The page title is the h2, so a page's own headings start one level below it.
      return block.level <= 1 ? <h3>{block.text}</h3> : block.level === 2 ? <h4>{block.text}</h4> : <h5>{block.text}</h5>;
    case "paragraph":
      return <p>{block.text}</p>;
    case "quote":
      return <blockquote>{block.text}</blockquote>;
    case "code":
      return (
        <pre>
          <code>{block.text}</code>
        </pre>
      );
    case "listItem":
      return <p>{block.text}</p>;
    case "diagram":
      // The window draws no diagram language: it says so and shows the source as written (S062).
      return (
        <figure className="codex-diagram">
          <figcaption role="note">This {block.language} diagram could not be drawn here; its source:</figcaption>
          <pre>
            <code>{block.source}</code>
          </pre>
        </figure>
      );
  }
}

function CodexPage({ page, onBack }: { page: CodexPageView; onBack: () => void }) {
  const blocks = page.blocks ?? [];
  return (
    <article className="codex-page" aria-label={`Codex page: ${page.title}`}>
      <button type="button" className="codex-back" onClick={onBack}>
        Back to the Codex
      </button>
      <h2>{page.title}</h2>
      {page.description ? <p className="codex-description">{page.description}</p> : null}
      <p className="codex-meta">
        {page.writtenByRun ? `Written by run ${page.writtenByRun} · as of ${when(page.asOf)}` : `As of ${when(page.asOf)}`}
      </p>
      {page.stale ? <p className="codex-stale">Out of date: {page.stale}</p> : null}
      {blocks.length === 0 ? (
        <pre className="codex-raw">{page.bodyMd}</pre>
      ) : (
        <div className="codex-body">
          {groups(blocks).map((g, i) =>
            g.kind === "list" ? (
              <ul key={i}>
                {g.items.map((t, j) => (
                  <li key={j}>{t}</li>
                ))}
              </ul>
            ) : (
              <Block key={i} block={g.block} />
            ),
          )}
        </div>
      )}
    </article>
  );
}
