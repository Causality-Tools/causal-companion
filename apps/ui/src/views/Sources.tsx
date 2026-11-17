import { useEffect, useRef, useState } from "react";
import {
  commands,
  events,
  type ExtractionBudgetView,
  type Failure,
  type FolderView,
  type ProjectSummary,
  type SourceView,
  type UnreadView,
  type WebPageView,
} from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/**
 * A project's sources (S157, S160, S161): its folders, the Working Folder marked, each other one with Make it the
 * Working Folder and Remove, and Add a folder…, which the core opens in the system's own dialog; folders dragged in
 * from the Finder are added too. Then the projects it draws on, each with Remove, and Add a project…. A Private
 * project added to one that is not Private is added only after the core's words say what changes. Last, the
 * documents with pages the app couldn't read (S043), each with its pages, why in the core's words, and Try
 * again, which has the core read that file once more. When the month's extraction budget holds new files back
 * (S047) it says so in the core's words, lists them, and Map them now asks for the person's own map.
 */
export function Sources({
  project,
  projects,
  acceptDrops = true,
  refresh = 0,
  onMapNow,
  onFoldersAdded,
}: {
  project: ProjectSummary;
  projects: ProjectSummary[];
  /** Whether a drop from the Finder comes here; not while a sheet that takes drops is open. */
  acceptDrops?: boolean;
  /** Counts what may have changed the files that wait (a map finished, the budget set): they are read again. */
  refresh?: number;
  /** Told when folders were added, so the suggestion card can ask whether packs fit their files (S118). */
  onFoldersAdded?: () => void;
  /** Starts the person's own map of the files that wait; without it they are only named. */
  onMapNow?: () => void;
}) {
  const [sources, setSources] = useState<SourceView[] | null>(null);
  const [folders, setFolders] = useState<FolderView[] | null>(null);
  const [pages, setPages] = useState<WebPageView[]>([]);
  const [address, setAddress] = useState("");
  const [fetching, setFetching] = useState(false);
  const [pending, setPending] = useState<{ other: string; words: string } | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [refused, setRefused] = useState<Failure[]>([]);
  const [unread, setUnread] = useState<UnreadView[]>([]);
  const [reading, setReading] = useState<string | null>(null);
  const [readWords, setReadWords] = useState<string | null>(null);
  const [budget, setBudget] = useState<ExtractionBudgetView | null>(null);

  useEffect(() => {
    commands
      .extractionBudget(project.id)
      .then((r) => (r.status === "ok" ? setBudget(r.data) : setFailure(r.error)))
      .catch(() => undefined);
  }, [project.id, refresh]);

  useEffect(() => {
    commands
      .unreadPages(project.id)
      .then((r) => (r.status === "ok" ? setUnread(r.data) : setFailure(r.error)))
      .catch(() => undefined);
    commands
      .webPages(project.id)
      .then((r) => (r.status === "ok" ? setPages(r.data) : setFailure(r.error)))
      .catch(() => undefined);
    commands
      .projectFolders(project.id)
      .then((r) => (r.status === "ok" ? setFolders(r.data) : setFailure(r.error)))
      .catch((e: unknown) => setFailure(notAnswering("The project's folders could not be read", e)));
    commands
      .projectSources(project.id)
      .then((r) => (r.status === "ok" ? setSources(r.data) : setFailure(r.error)))
      .catch((e: unknown) => setFailure(notAnswering("The project's sources could not be read", e)));
  }, [project.id]);

  const change = (other: string, on: boolean) => {
    setPending(null);
    setFailure(null);
    commands
      .drawOn(project.id, other, on)
      .then((r) => (r.status === "ok" ? setSources(r.data) : setFailure(r.error)))
      .catch((e: unknown) => setFailure(notAnswering("The change could not be saved; nothing changed", e)));
  };

  // Told when folders were added (S118), kept in a ref so the drop listener is not made again each render.
  const foldersAdded = useRef(onFoldersAdded);
  foldersAdded.current = onFoldersAdded;

  // Folders dragged in from the Finder: the core holds the drop and adds it here (S161).
  useEffect(() => {
    if (!acceptDrops) return;
    let gone = false;
    const stop = events.foldersDropped.listen((e) => {
      if (gone) return;
      setFailure(null);
      commands
        .addDropped(project.id, e.payload.id)
        .then((r) => {
          if (r.status !== "ok") return setFailure(r.error);
          setFolders(r.data.folders);
          setRefused(r.data.refused);
          foldersAdded.current?.();
        })
        .catch((err: unknown) => setFailure(notAnswering("The folders could not be added; nothing changed", err)));
    });
    return () => {
      gone = true;
      void stop.then((unlisten) => unlisten()).catch(() => undefined);
    };
  }, [project.id, acceptDrops]);

  const addFolder = () => {
    setFailure(null);
    setRefused([]);
    commands
      .addFolder(project.id)
      .then((r) => {
        if (r.status !== "ok") return setFailure(r.error);
        setFolders(r.data);
        onFoldersAdded?.();
      })
      .catch((e: unknown) => setFailure(notAnswering("The folder could not be added; nothing changed", e)));
  };

  // A Working Folder that would leave the Working Document behind, waiting for the person's yes (S167).
  const [leaving, setLeaving] = useState<{ path: string; words: string } | null>(null);
  const changeFolder = (path: string, working: boolean, confirmed = false) => {
    setFailure(null);
    setLeaving(null);
    commands
      .changeFolder(project.id, path, working, confirmed)
      .then((r) => {
        if (r.status === "ok") return setFolders(r.data);
        if (r.error.problem === "app/working-document-left") return setLeaving({ path, words: r.error.message });
        setFailure(r.error);
      })
      .catch((e: unknown) => setFailure(notAnswering("The change could not be saved; nothing changed", e)));
  };

  // A web address, fetched once into the Working Folder (S169); Fetch again asks first, in the core.
  const fetchPage = (url: string, again: boolean) => {
    setFailure(null);
    setFetching(true);
    commands
      .addWebAddress(project.id, url, again)
      .then((r) => {
        if (r.status !== "ok") return setFailure(r.error);
        setPages(r.data);
        if (!again) setAddress("");
      })
      .catch((e: unknown) => setFailure(notAnswering("The address could not be fetched; nothing was saved", e)))
      .finally(() => setFetching(false));
  };
  const removePage = (url: string) => {
    commands
      .removeWebPage(project.id, url)
      .then((r) => (r.status === "ok" ? setPages(r.data) : setFailure(r.error)))
      .catch((e: unknown) => setFailure(notAnswering("The change could not be saved; nothing changed", e)));
  };

  // Try again on a document with pages the app couldn't read: the core reads that file once more (S043).
  const tryAgain = (path: string) => {
    setFailure(null);
    setReadWords(null);
    setReading(path);
    commands
      .readAgain(project.id, path)
      .then((r) => {
        if (r.status !== "ok") return setFailure(r.error);
        setUnread(r.data.unread);
        setReadWords(r.data.words);
      })
      .catch((e: unknown) => setFailure(notAnswering("The file could not be read again; nothing changed", e)))
      .finally(() => setReading(null));
  };

  const add = (other: string) => {
    if (!other) return;
    commands
      .drawOnWarning(project.id, other)
      .then((r) => {
        if (r.status !== "ok") return setFailure(r.error);
        if (r.data) setPending({ other, words: r.data });
        else change(other, true);
      })
      .catch((e: unknown) => setFailure(notAnswering("What would change could not be read", e)));
  };

  const drawn = new Set((sources ?? []).map((s) => s.id));
  const addable = projects.filter((p) => p.id !== project.id && !drawn.has(p.id));
  return (
    <section className="sources" aria-label="Sources">
      <h3>Sources</h3>
      <p className="muted">Folders:</p>
      <ul className="source-list">
        {(folders ?? []).map((f) => (
          <li key={f.path} className={f.unreadable ? "source gone" : f.working ? "source working" : "source"}>
            <span className="source-name" title={f.path}>
              {f.name}
            </span>{" "}
            <span className="muted">{f.words}</span>{" "}
            {f.working ? null : (
              <>
                <button type="button" onClick={() => changeFolder(f.path, true)} aria-label={`Make ${f.name} the Working Folder`}>
                  Make it the Working Folder
                </button>{" "}
                <button type="button" onClick={() => changeFolder(f.path, false)} aria-label={`Remove ${f.name}`}>
                  Remove
                </button>
              </>
            )}
          </li>
        ))}
      </ul>
      {leaving ? (
        <div className="sharing-change" role="alertdialog" aria-label="The Working Document would be left">
          <p>{leaving.words}</p>
          <div className="form-buttons">
            <button type="button" onClick={() => changeFolder(leaving.path, true, true)}>
              Change it anyway
            </button>
            <button type="button" onClick={() => setLeaving(null)}>
              Cancel
            </button>
          </div>
        </div>
      ) : null}
      <p>
        <button type="button" onClick={addFolder}>
          Add a folder…
        </button>{" "}
        <span className="muted">or drag folders in from the Finder</span>
      </p>
      {refused.map((r) => (
        <FailureNotice key={r.message} failure={r} />
      ))}
      <p className="muted">Web pages, saved into the Working Folder:</p>
      <ul className="source-list">
        {pages.map((w) => (
          <li key={w.url} className="source">
            <span className="source-name" title={w.url}>
              {w.file}
            </span>{" "}
            <span className="muted">{`from ${w.url} · saved ${w.saved}`}</span>{" "}
            <button type="button" onClick={() => fetchPage(w.url, true)} aria-label={`Fetch ${w.url} again`}>
              Fetch again
            </button>{" "}
            <button type="button" onClick={() => removePage(w.url)} aria-label={`Remove ${w.url}`}>
              Remove
            </button>
          </li>
        ))}
      </ul>
      <form
        className="web-address"
        aria-label="Add a web address"
        onSubmit={(e) => {
          e.preventDefault();
          if (address.trim()) fetchPage(address.trim(), false);
        }}
      >
        <input type="url" aria-label="Web address" value={address} onChange={(e) => setAddress(e.target.value)} />
        <button type="submit" disabled={fetching || !address.trim()}>
          {fetching ? "Fetching…" : "Add a web address…"}
        </button>
      </form>
      <p className="muted">From other projects, read as they stand and never mapped again:</p>
      {sources && sources.length === 0 ? <p className="muted">None yet.</p> : null}
      <ul className="source-list">
        {(sources ?? []).map((s) => (
          <li key={s.id} className={s.gone ? "source gone" : "source"}>
            <span className="source-name">{s.name}</span> <span className="muted">{s.words}</span>{" "}
            {s.organisation ? (
              <span className="muted">Your organisation's folder, set in Settings.</span>
            ) : (
              <button type="button" onClick={() => change(s.id, false)} aria-label={`Remove ${s.name}`}>
                Remove
              </button>
            )}
          </li>
        ))}
      </ul>
      {pending ? (
        <div className="sharing-change" role="alertdialog" aria-label="Drawing on a Private project">
          <p>{pending.words}</p>
          <div className="form-buttons">
            <button type="button" onClick={() => change(pending.other, true)}>
              Add it anyway
            </button>
            <button type="button" onClick={() => setPending(null)}>
              Cancel
            </button>
          </div>
        </div>
      ) : addable.length > 0 ? (
        <label>
          Add a project…
          <select value="" onChange={(e) => add(e.target.value)}>
            <option value="">Choose one</option>
            {addable.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
                {p.private ? " (Private)" : ""}
              </option>
            ))}
          </select>
        </label>
      ) : null}
      {unread.length > 0 ? (
        <>
          <p className="muted">Couldn't read:</p>
          <ul className="source-list" aria-label="Couldn't read">
            {unread.map((u) => (
              <li key={u.path} className="source gone">
                <span className="source-name" title={u.path}>
                  {u.name}
                </span>{" "}
                <span className="muted">{u.pages}</span>{" "}
                <button type="button" disabled={reading !== null} onClick={() => tryAgain(u.path)} aria-label={`Try again on ${u.name}`}>
                  {reading === u.path ? "Reading…" : "Try again"}
                </button>
                <p className="muted">{u.why}</p>
              </li>
            ))}
          </ul>
        </>
      ) : null}
      {readWords ? <p role="status">{readWords}</p> : null}
      {budget?.waitingWords ? (
        <div className="sources-waiting" role="group" aria-label="Waiting for the budget">
          <p role="status">{budget.waitingWords}</p>
          <ul className="source-list" aria-label="Waiting">
            {budget.waiting.map((w) => (
              <li key={w} className="source">
                <span className="source-name" title={w}>
                  {w.split("/").pop()}
                </span>
              </li>
            ))}
          </ul>
          {onMapNow ? (
            <button type="button" onClick={onMapNow}>
              Map them now
            </button>
          ) : null}
        </div>
      ) : null}
      {failure ? <FailureNotice failure={failure} /> : null}
    </section>
  );
}
