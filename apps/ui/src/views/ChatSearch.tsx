import { useEffect, useRef, useState, type FormEvent } from "react";
import { commands, type ChatHitView, type ChatSearchView, type Failure } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

export type ChatSearchProps = {
  /** The project open now: "This project" searches it, and only its Private hits are whole. */
  project: string;
  /** Opens a hit: its project, at its turn; a Private project's title-only hit opens the project. */
  onOpen: (hit: ChatHitView) => void;
};

/**
 * Search across chats (S115): full-text over the chats' titles and turns, in this project or all of them, by
 * the core. Each hit names its chat's title and its turn's question with the words around what matched, and
 * opens the chat at that turn. A Private project not open comes back from the core with its title and name
 * only, and opens that project. A project the core could not read is named with why. The search runs again
 * when another project opens, so a Private project's hits are whole once it is open.
 */
export function ChatSearch({ project, onOpen }: ChatSearchProps) {
  const [words, setWords] = useState("");
  const [all, setAll] = useState(false);
  const [found, setFound] = useState<ChatSearchView | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  // The words and scope last searched, read again when the open project changes.
  const asked = useRef<{ words: string; all: boolean } | null>(null);
  const latest = useRef(0);

  const search = (w: string, everywhere: boolean) => {
    asked.current = { words: w, all: everywhere };
    const n = ++latest.current;
    commands
      .searchChats(w, everywhere, project)
      .then((r) => {
        if (n !== latest.current) return;
        setFailure(r.status === "ok" ? null : r.error);
        setFound(r.status === "ok" ? r.data : null);
      })
      .catch((e: unknown) => n === latest.current && setFailure(notAnswering("The chats could not be searched", e)));
  };

  useEffect(() => {
    if (asked.current) search(asked.current.words, asked.current.all);
    // Only when the open project changes.
  }, [project]);

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (words.trim() === "") return;
    search(words, all);
  };
  const scope = (everywhere: boolean) => {
    setAll(everywhere);
    if (asked.current) search(asked.current.words, everywhere);
  };

  return (
    <section className="pane-section chat-search" aria-label="Search chats">
      <h3 className="pane-heading">Search chats</h3>
      <form role="search" aria-label="Search your chats" onSubmit={submit}>
        <input type="search" aria-label="Words to find" value={words} onChange={(e) => setWords(e.target.value)} placeholder="Find in your chats" />
      </form>
      <div className="form-buttons" role="group" aria-label="Where to search">
        <button type="button" aria-pressed={!all} onClick={() => scope(false)}>
          This project
        </button>
        <button type="button" aria-pressed={all} onClick={() => scope(true)}>
          All
        </button>
      </div>
      {failure ? <FailureNotice failure={failure} /> : null}
      {found ? (
        found.hits.length === 0 && found.unsearched.length === 0 ? (
          <p className="muted small">Nothing in your chats matches.</p>
        ) : (
          <ul className="chat-hits" aria-label="Chats found">
            {found.hits.map((h, i) => (
              <li key={i}>
                <button type="button" className="chat-hit" onClick={() => onOpen(h)}>
                  <span className="chat-hit-title">{h.title}</span>
                  {all || h.project !== project ? <span className="muted small"> · {h.name}</span> : null}
                  {h.titleOnly ? (
                    <span className="muted small chat-hit-private">Private: open the project to see what matched.</span>
                  ) : (
                    <>
                      {h.question && h.question !== h.title ? <span className="small chat-hit-question">{h.question}</span> : null}
                      <span className="small chat-hit-snippet">
                        {(h.snippet ?? []).map((p, j) => (p.hit ? <mark key={j}>{p.text}</mark> : <span key={j}>{p.text}</span>))}
                      </span>
                    </>
                  )}
                </button>
              </li>
            ))}
            {found.unsearched.map((u) => (
              <li key={u.project} role="note" className="muted small">
                {u.name} could not be searched: {u.why}
              </li>
            ))}
          </ul>
        )
      ) : null}
    </section>
  );
}
