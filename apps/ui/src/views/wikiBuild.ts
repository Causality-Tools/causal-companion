import type { CodexEntryView, CodexTree, MapFrame } from "../bindings";

/** The pages a map is about to write to the Wiki, as the core lays them out (S298). */
export type WikiPlan = Extract<MapFrame, { kind: "wikiPlan" }>;
/** One page of that plan as the map gets to it: being written, written, or not written with why (S298). */
export type WikiPageTold = Extract<MapFrame, { kind: "wikiPage" }>;

/**
 * The Wiki as a running map tells it (S299): the plan, the newest telling of each page, the page being written
 * now, the newest telling of all, and the line of finished pages to show. It only keeps what the core said:
 * every count, order and reason here is the core's.
 */
export type WikiBuild = {
  plan: WikiPlan | null;
  /** The newest telling of each page, by its path. */
  pages: Readonly<Record<string, WikiPageTold | undefined>>;
  /** The page being written now, until the core says how it ended. */
  writing: WikiPageTold | null;
  /** The newest telling of any page: how far the map has got. */
  last: WikiPageTold | null;
  /**
   * The finished pages to show: the newest last, and before it the page a model last wrote for, if one was
   * written before the newest and is still in the line, so that it is shown through first. Once a page a model
   * wrote for is the newest, only another such page follows it. Never more than two:
   * however fast pages are written, what is shown is at most one page behind.
   */
  line: readonly string[];
};

export const NO_WIKI_BUILD: WikiBuild = { plan: null, pages: {}, writing: null, last: null, line: [] };

/** Whether the plan says a page waits on a model: such a page holds new writing, and is shown through. */
export function waitsOnModel(plan: WikiPlan | null, path: string): boolean {
  return plan?.folders.some((f) => f.pages.some((p) => p.path === path && p.waits)) ?? false;
}

/** The build after one more frame of the map's channel; `null` is a map starting, which has told nothing yet. */
export function wikiTold(build: WikiBuild, frame: WikiPlan | WikiPageTold | null): WikiBuild {
  if (frame === null) return NO_WIKI_BUILD;
  // The plan grows as the map reads (S300): a fuller plan keeps what was told of each page.
  if (frame.kind === "wikiPlan") return { ...build, plan: frame };
  const pages = { ...build.pages, [frame.path]: frame };
  const writing = frame.state === "writing" ? frame : build.writing?.path === frame.path ? null : build.writing;
  const held = build.line.filter((p) => p !== frame.path && waitsOnModel(build.plan, p)).slice(-1);
  // A page with no new writing (the index, a list) never takes the newest place from one a model wrote for: the
  // view stays on the writing, and ends on the front page, not on the index's list of paths.
  const passed = held.length > 0 && held[0] === build.line[build.line.length - 1] && !waitsOnModel(build.plan, frame.path);
  const line = frame.state === "written" && !passed ? [...held, frame.path] : build.line;
  return { plan: build.plan, pages, writing, last: frame, line };
}

/** What a map tells of the open project's Wiki, kept where the status bar, the build view and the Wiki view can all read it. */
export type WikiTelling = {
  /** The build of a project's Wiki as told so far; nothing told for any project but the one last heard of. */
  get: (project: string) => WikiBuild;
  subscribe: (heard: () => void) => () => void;
  /** One frame of a project's map; `null` as a map of it starts. Another project's frames are let go. */
  tell: (project: string, frame: WikiPlan | WikiPageTold | null) => void;
};

/** A place to keep what a map tells of the Wiki, outside any one view, so a view that opens late has it all. */
export function wikiTelling(): WikiTelling {
  let of: string | null = null;
  let build = NO_WIKI_BUILD;
  const heard = new Set<() => void>();
  return {
    get: (project) => (project === of ? build : NO_WIKI_BUILD),
    subscribe: (fn) => {
      heard.add(fn);
      return () => void heard.delete(fn);
    },
    tell: (project, frame) => {
      if (frame === null) of = project;
      else if (project !== of) return;
      const next = wikiTold(build, frame);
      if (next === build) return;
      build = next;
      for (const fn of heard) fn();
    },
  };
}

/** How a page stands in the tree while a map writes: kept from before, still to come, being written, written, or not. */
export type WikiRowState = "kept" | "toCome" | "writing" | "written" | "notWritten";
export type WikiRow = {
  path: string;
  title: string;
  state: WikiRowState;
  /** Why it was not written, in the core's sentence. */
  why: string | null;
  /** Out of date: the rows it was written from have changed since; not said while a map runs. */
  stale: boolean;
  /** There is a page to open; a folder with no page of its own opens none. */
  opens: boolean;
  /** The pages kept under it (S439). */
  rows?: WikiRow[];
};
export type WikiFolderRows = { name: string; rows: WikiRow[] };

/** A page to draw a row for, and what is kept under it: the plan names pages alone. */
type Page = { path: string; title: string; pages?: CodexEntryView[] };

/** Pages without those a plan already lists, and without the folders that then hold none. */
function besides(pages: CodexEntryView[], listed: Set<string>): CodexEntryView[] {
  return pages.flatMap((p) => {
    const under = besides(p.pages ?? [], listed);
    if (listed.has(p.path)) return under;
    return p.folder && under.length === 0 ? [] : [{ ...p, pages: under }];
  });
}

/** Pages and every page under them, in the order they are drawn. */
function withUnder(pages: CodexEntryView[]): CodexEntryView[] {
  return pages.flatMap((p) => [p, ...withUnder(p.pages ?? [])]);
}

/** Rows and every row under them, in the order they are drawn. */
export function everyRow(rows: WikiRow[]): WikiRow[] {
  return rows.flatMap((r) => [r, ...everyRow(r.rows ?? [])]);
}

/** The rows a page is under, outermost first; none when it is not among them. */
export function rowsOver(rows: WikiRow[], path: string): WikiRow[] | null {
  for (const r of rows) {
    if (r.path === path) return [];
    const below = r.rows ? rowsOver(r.rows, path) : null;
    if (below) return [r, ...below];
  }
  return null;
}

/**
 * The tree to draw: the Wiki as it is kept, and over it what a map has told. With a plan, the plan's folders
 * lead while the map runs, each as the core laid it out, followed by what else the Wiki keeps in that folder; then
 * the Wiki's other folders. A planned page not yet kept is still to come, and is drawn only while the map runs. Once
 * it has ended the tree is the Wiki's own, its pages in their folders (S439), and after them, in each folder, the
 * pages the map could not write.
 */
export function wikiRows(tree: CodexTree | null, build: WikiBuild, running: boolean): WikiFolderRows[] {
  const kept = new Map((tree?.folders ?? []).flatMap((f) => withUnder(f.pages).map((p) => [p.path, p] as const)));
  const row = ({ path, title, pages }: Page): WikiRow | null => {
    const told = build.pages[path];
    const there = kept.get(path);
    const state: WikiRowState = told?.state ?? (there ? "kept" : "toCome");
    if (state === "toCome" && !running) return null;
    return {
      path,
      title,
      state,
      why: told?.state === "notWritten" ? (told.why ?? null) : null,
      // While a map runs, what it has not reached yet is not called out of date: the map is bringing the Wiki up to
      // date, and a page it leaves out of date is marked again once it ends.
      stale: !running && (state === "kept" || state === "notWritten") && !!there?.stale,
      opens: state === "written" || (!!there && !there.folder),
      ...(pages?.length ? { rows: rows(pages) } : {}),
    };
  };
  const rows = (pages: Page[]): WikiRow[] => pages.map(row).filter((r) => r !== null);
  const planned = build.plan?.folders ?? [];
  const inPlan = new Set(planned.flatMap((f) => f.pages.map((p) => p.path)));
  const names = new Set(planned.map((f) => f.name));
  const keptIn = (name: string) => (tree?.folders ?? []).filter((f) => f.name === name).flatMap((f) => f.pages);
  return [
    ...planned.map((f) => ({
      name: f.name,
      rows: running ? [...rows(f.pages), ...rows(besides(keptIn(f.name), inPlan))] : [...rows(keptIn(f.name)), ...rows(f.pages.filter((p) => !kept.has(p.path)))],
    })),
    ...(tree?.folders ?? []).filter((f) => !names.has(f.name)).map((f) => ({ name: f.name, rows: rows(f.pages) })),
  ].filter((f) => f.rows.length > 0);
}
