import { useEffect, useRef, useState } from "react";
import { commands, type CodexPageView, type Failure } from "../bindings";
import { prefersReducedMotion } from "../tokens";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";
import { useLiveWiki } from "./useLiveWiki";
import { WikiReveal } from "./WikiReveal";
import { WikiTree, WikiWriting } from "./WikiTree";
import "./wiki.stage.css";
import { waitsOnModel, type WikiTelling } from "./wikiBuild";

/** How long a page that has been shown through stays before the next in line takes its place: paced, and still. */
const STAYS_MS = 1400;
const STAYS_STILL_MS = 4000;

/**
 * The Wiki in the build view (S299, ADR 0116): what the map is writing now, the tree filling in as pages are
 * written with those to come shown faint, and the newest finished page revealed at reading pace as the text the
 * page keeps. A page a model wrote for is shown through before the newest takes its place, and is never more
 * than one page behind; a page the person opens from the tree stays, shown whole, until they go back to the
 * newest. A read that fails says so and leaves what is shown as it was.
 */
export function WikiBuildPanel({ project, telling, mapping, refresh = 0 }: { project: string; telling: WikiTelling; mapping: boolean; refresh?: number }) {
  const { build, failure, folders } = useLiveWiki(project, telling, mapping, refresh);
  const [chosen, setChosen] = useState<string | null>(null);
  // The pages of the line already shown through: all but the newest as the panel opens, so nothing is replayed.
  const [shown, setShown] = useState<ReadonlySet<string>>(() => new Set(build.line.slice(0, -1)));
  const [page, setPage] = useState<CodexPageView | null>(null);
  const [unread, setUnread] = useState<Failure | null>(null);

  const newest = build.line.find((p, i) => !shown.has(p) || i === build.line.length - 1) ?? null;
  const want = chosen ?? newest;
  // Read again when the map writes the page on show afresh.
  const told = want ? build.pages[want] : undefined;
  const written = told?.state === "written" ? told : null;

  // The wanted page, read from the core: one read out at a time, and only the newest want is kept.
  const reads = useRef({ live: true, out: false, want: null as string | null, stale: false });
  const read = () => {
    const r = reads.current;
    if (r.want === null) return;
    if (r.out) {
      r.stale = true;
      return;
    }
    const path = r.want;
    r.out = true;
    r.stale = false;
    const done = () => {
      r.out = false;
      if (r.live && (r.stale || r.want !== path)) read();
    };
    commands
      .codexPage(project, path)
      .then((got) => {
        if (r.live && r.want === path) {
          if (got.status === "ok") {
            setPage(got.data);
            setUnread(null);
          } else setUnread(got.error);
        }
        done();
      })
      .catch((e: unknown) => {
        if (r.live && r.want === path) setUnread(notAnswering("The page could not be opened", e));
        done();
      });
  };
  useEffect(() => {
    reads.current.live = true;
    return () => {
      reads.current.live = false;
    };
  }, []);
  useEffect(() => {
    reads.current.want = want;
    if (want === null) setPage(null);
    else read();
  }, [want, written]);

  // A page shown through makes way for the next in line after a moment; the newest stays.
  const waiting = page !== null && chosen === null && page.path !== build.line[build.line.length - 1] && build.line.includes(page.path);
  // It is hurried only for new writing: a page a model wrote for behind it, or a newer page it has given way to.
  const pressed = page !== null && (want !== page.path || (waiting && waitsOnModel(build.plan, build.line[build.line.length - 1])));
  const [through, setThrough] = useState<string | null>(null);
  useEffect(() => {
    if (!waiting || through !== page?.path) return;
    const path = through;
    const timer = setTimeout(() => setShown((s) => new Set(s).add(path)), prefersReducedMotion() ? STAYS_STILL_MS : STAYS_MS);
    return () => clearTimeout(timer);
  }, [waiting, through, page?.path]);

  const open = (path: string) => {
    setUnread(null);
    setChosen(path);
  };
  const follow = () => {
    setUnread(null);
    setShown(new Set(build.line.slice(0, -1)));
    setChosen(null);
  };
  const quiet = !build.plan && !build.last;

  return (
    <div className="wiki-panel">
      <header className="wiki-panel-head">
        <p className="stage-eyebrow">Wiki</p>
        <WikiWriting build={build} />
        {quiet && mapping ? <p className="wiki-panel-note">Its pages are written after the documents are read, summarised and joined, and appear here one by one.</p> : null}
      </header>
      {failure ? <FailureNotice failure={failure} /> : null}
      {quiet && folders.length === 0 ? null : (
        <div className="wiki-panel-tree">
          <WikiTree folders={folders} onOpenPage={open} chosen={page?.path ?? null} follow />
        </div>
      )}
      {unread ? <FailureNotice failure={unread} /> : null}
      {page ? (
        <section className="wiki-panel-page" aria-label="The page on show">
          <p className="wiki-panel-which">
            <span className="stage-quiet">
              {chosen !== null ? "The page you opened" : waiting ? "Written just now" : mapping ? "Newest page" : "The last page written"}
            </span>
            {chosen !== null ? (
              <button type="button" className="stage-button" onClick={newest !== null ? follow : () => setChosen(null)}>
                {newest !== null ? "Back to the newest page" : "Close the page"}
              </button>
            ) : null}
          </p>
          <div className="wiki-panel-reader">
            <WikiReveal
              key={`${page.path} ${page.asOf}`}
              page={page}
              whole={chosen !== null}
              hurried={pressed}
              onRevealed={setThrough}
            />
          </div>
        </section>
      ) : null}
    </div>
  );
}
