import { useEffect, useLayoutEffect, useRef } from "react";
import { prefersReducedMotion } from "../tokens";
import "./wiki.stage.css";
import { Fold, useFolds } from "./folds";
import { everyRow, rowsOver, type WikiBuild, type WikiFolderRows, type WikiRow, type WikiRowState } from "./wikiBuild";

/** How long after the one before it a row of the same batch begins to ease, and the longest any waits. */
const STAGGER_MS = 22;
const STAGGER_MOST_MS = 330;
/** How long the tree leaves its scroll alone after the person has moved it. */
const HANDS_OFF_MS = 6000;
/** A folder of more pages than this starts closed, so the Wiki's folders are seen before any one's pages (S439). */
const FOLDER_OPENS = 12;

const CLASS: Record<WikiRowState, string> = { kept: "kept", toCome: "to-come", writing: "writing", written: "written", notWritten: "not-written" };

/**
 * What the map is writing in the Wiki now, in the core's numbers (S299): "Writing page 4 of 19" with the page's
 * title while one is being written, how many are written between pages and once it has ended, and how many pages
 * it will write before the first. Nothing where no map has told anything.
 */
export function WikiWriting({ build, mapping = true }: { build: WikiBuild; mapping?: boolean }) {
  const { writing, last, plan } = build;
  if (!writing && !last && !plan) return null;
  // While documents are read the plan is still growing (the core says so): no "of" count reads as a whole Wiki.
  const growing = plan?.growing ?? false;
  const more = growing && mapping;
  return (
    <div className="wiki-writing" role="status" aria-label="The Wiki now">
      <p className="wiki-writing-line">
        {writing
          ? growing
            ? `Writing page ${writing.number}`
            : `Writing page ${writing.number} of ${writing.total}`
          : last
            ? growing
              ? `Wiki pages written so far: ${last.written}`
              : `Wiki pages written: ${last.written} of ${last.total}`
            : `${plan?.total} Wiki ${plan?.total === 1 ? "page" : "pages"} to write${growing ? " so far" : ""}`}
      </p>
      {/* Kept while pages are still to come, so the line never jumps between them; gone once all are written. */}
      {writing || more || !last || last.written < last.total ? (
        <p className="wiki-writing-title" title={writing?.title}>
          {writing ? writing.title : more ? "More as each document is read" : " "}
        </p>
      ) : null}
    </div>
  );
}

type RowProps = {
  row: WikiRow;
  delay: (path: string) => number;
  fresh: (path: string) => boolean;
  chosen: string | null;
  onOpenPage: (path: string) => void;
  /** Which rows with pages under them are open; none when the tree is drawn whole. */
  folds: ReturnType<typeof useFolds> | null;
};

function Row(props: RowProps) {
  const { row, folds, onOpenPage } = props;
  const delay = props.delay(row.path);
  const fresh = props.fresh(row.path);
  const chosen = props.chosen === row.path;
  const under = row.rows ?? [];
  const open = !folds || folds.isOpen(row.path);
  const fold = (to: boolean) => folds?.set([row.path], to);
  // A folder with no page of its own opens and closes by its name, as a folder does.
  const folder = under.length > 0 && !row.opens;
  return (
    <li
      className={`wiki-row ${CLASS[row.state]}${fresh ? " fresh" : ""}${chosen ? " chosen" : ""}`}
      data-path={row.path}
      style={delay > 0 ? { transitionDelay: `${delay}ms`, animationDelay: `${delay}ms` } : undefined}
    >
      <div className="wiki-row-line">
        {folds && under.length > 0 && !folder ? <Fold className="wiki-fold" open={open} onFold={fold} label={`Pages under ${row.title}`} /> : null}
        {folder && folds ? (
          <Fold className="wiki-fold codex-entry" open={open} onFold={fold}>
            {row.title}
          </Fold>
        ) : row.opens ? (
          <button type="button" className="codex-entry" aria-current={chosen ? "page" : undefined} onClick={() => onOpenPage(row.path)}>
            {row.title}
          </button>
        ) : (
          <span className="codex-entry wiki-no-page">{row.title}</span>
        )}
        {row.state === "writing" ? (
          <span className="wiki-mark">being written</span>
        ) : row.state === "toCome" ? (
          <span className="wiki-mark">to come</span>
        ) : row.state === "notWritten" ? (
          <span className="tag">not written</span>
        ) : null}
        {row.stale ? <span className="tag">out of date</span> : null}
      </div>
      {row.why ? <p className="wiki-why">{row.why}</p> : null}
      {under.length > 0 && open ? (
        <ul>
          {under.map((r) => (
            <Row key={r.path} {...props} row={r} />
          ))}
        </ul>
      ) : null}
    </li>
  );
}

/**
 * The Wiki's tree: its folders and pages, and while a map writes, each page as the map has got to it (S299). A
 * page still to come is faint and opens nothing; the one being written says so; a page not written says why;
 * a row eases in as it arrives and again as it is written, the rows of one burst one after another. Under
 * reduced motion rows are there, whole, at once. `follow` keeps the page being written in sight in the tree's
 * own scroll, never the window's, and leaves the scroll alone once the person has moved it. With `folding`, its
 * folders and the pages with pages under them open and close (S439): a large folder starts closed, unless a map is
 * writing, and what the page on show is under is opened for it.
 */
export function WikiTree({
  folders,
  onOpenPage,
  chosen = null,
  follow = false,
  folding,
}: {
  folders: WikiFolderRows[];
  onOpenPage: (path: string) => void;
  /** The page on show, marked in the tree. */
  chosen?: string | null;
  follow?: boolean;
  /** Names this tree, whose folders then open and close and are found again as they were left. */
  folding?: string;
}) {
  const nav = useRef<HTMLElement>(null);
  // How each row last stood, when it was last touched by the person, and what each row waits before easing.
  const seen = useRef(new Map<string, WikiRowState>());
  const fresh = useRef(new Set<string>());
  const delays = useRef(new Map<string, number>());
  const touched = useRef(0);
  const first = useRef(true);

  // A row that has just arrived, or has just been written, eases after the one before it in the same batch.
  const still = prefersReducedMotion();
  let batch = 0;
  for (const f of folders) {
    for (const r of everyRow(f.rows)) {
      const before = seen.current.get(r.path);
      if (before === r.state) continue;
      seen.current.set(r.path, r.state);
      const arrived = before === undefined && !first.current;
      const written = before !== undefined && r.state === "written";
      if (written) fresh.current.add(r.path);
      if (!arrived && !written) delays.current.delete(r.path);
      else delays.current.set(r.path, still ? 0 : Math.min(batch++ * STAGGER_MS, STAGGER_MOST_MS));
    }
  }
  first.current = false;

  const writing = folders.flatMap((f) => everyRow(f.rows)).find((r) => r.state === "writing")?.path ?? null;
  const latest = follow ? (writing ?? [...fresh.current].pop() ?? null) : null;
  useEffect(() => {
    const box = nav.current;
    if (!box || latest === null || Date.now() - touched.current < HANDS_OFF_MS) return;
    const row = [...box.querySelectorAll<HTMLElement>("[data-path]")].find((el) => el.dataset.path === latest);
    if (!row || typeof box.scrollTo !== "function") return;
    const at = row.getBoundingClientRect().top - box.getBoundingClientRect().top + box.scrollTop;
    const room = box.clientHeight;
    if (at >= box.scrollTop && at + row.offsetHeight <= box.scrollTop + room) return;
    box.scrollTo({ top: Math.max(0, at - room / 2), behavior: still ? "auto" : "smooth" });
  }, [latest]);
  const folds = useFolds(folding ?? "");
  const folderKey = (name: string) => `folder:${name}`;
  // Opened once for each page shown, so a folder the person then closes stays closed.
  const holds = folding && chosen ? folders.find((f) => rowsOver(f.rows, chosen)) : undefined;
  const over = holds && chosen ? [folderKey(holds.name), ...(rowsOver(holds.rows, chosen) ?? []).map((r) => r.path)] : [];
  useLayoutEffect(() => folds.set(over, true), [chosen, over.join("\n")]);
  const hands = () => {
    touched.current = Date.now();
  };

  if (folders.length === 0) return <p className="empty side-empty">No Wiki pages yet</p>;
  // While a map has told anything of a page, every row carries a mark of how it stands.
  const building = folders.some((f) => everyRow(f.rows).some((r) => r.state !== "kept"));
  const row = { delay: (p: string) => delays.current.get(p) ?? 0, fresh: (p: string) => fresh.current.has(p), chosen, onOpenPage, folds: folding ? folds : null };
  return (
    <nav ref={nav} className={`codex${building ? " building" : ""}${folding ? " folding" : ""}`} aria-label="Wiki" onWheel={hands} onPointerDown={hands} onKeyDown={hands}>
      {folders.map((f) => {
        const open = !folding || folds.isOpen(folderKey(f.name), building || f.rows.length <= FOLDER_OPENS);
        return (
          <section key={f.name} className="codex-folder" aria-label={f.name}>
            <h3>
              {folding ? (
                <Fold open={open} onFold={(to) => folds.set([folderKey(f.name)], to)}>
                  {f.name}
                </Fold>
              ) : (
                f.name
              )}
            </h3>
            {open ? (
              <ul>
                {f.rows.map((r) => (
                  <Row key={r.path} {...row} row={r} />
                ))}
              </ul>
            ) : null}
          </section>
        );
      })}
    </nav>
  );
}
