import { useEffect, useState } from "react";
import { commands, type Failure, type ModuleSuggestionView } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/**
 * The suggestion card in the Companion pane (S118): the packs System One found fit the project's files,
 * for the person to accept or decline. Nothing is switched on until they accept. The core decides whether
 * files have arrived since it last asked; the window asks it on opening the project and whenever `refresh`
 * changes (a map finished, folders added). View state only: which packs are ticked.
 */
export function ModuleSuggestion({ project, refresh = 0 }: { project: string; refresh?: number }) {
  const [card, setCard] = useState<ModuleSuggestionView | null>(null);
  const [ticked, setTicked] = useState<string[]>([]);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [said, setSaid] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let gone = false;
    commands
      .suggestModules(project)
      .then((r) => {
        if (gone) return;
        if (r.status === "ok") {
          setCard(r.data);
          setTicked(r.data.modules.map((m) => m.name));
          setFailure(null);
        } else setFailure(r.error);
      })
      .catch((e: unknown) => {
        if (!gone) setFailure(notAnswering("The packs could not be suggested", e));
      });
    return () => {
      gone = true;
    };
  }, [project, refresh]);

  const accept = () => {
    if (!card) return;
    setBusy(true);
    commands
      .acceptModules(project, ticked)
      .then((r) => {
        if (r.status !== "ok") return setFailure(r.error);
        const main = r.data.find((m) => m.primary);
        const added = r.data.filter((m) => ticked.includes(m.name)).map((m) => m.title);
        setSaid(
          card.kind === "adds"
            ? `${added.join(", ")} is now used too. The next map reads every document again with it.`
            : main
              ? `${main.title} is the Main pack. The next map reads every document again with it.`
              : "The packs are on. The next map reads every document again with them.",
        );
        setCard(null);
        setFailure(null);
      })
      .catch((e: unknown) => setFailure(notAnswering("The packs could not be switched on; nothing changed", e)))
      .finally(() => setBusy(false));
  };

  const decline = () => {
    setBusy(true);
    commands
      .declineModules(project)
      .then((r) => {
        if (r.status !== "ok") return setFailure(r.error);
        setCard(r.data);
        setSaid(null);
        setFailure(null);
      })
      .catch((e: unknown) => setFailure(notAnswering("The card could not be put away", e)))
      .finally(() => setBusy(false));
  };

  const toggle = (name: string) =>
    setTicked((t) => (t.includes(name) ? t.filter((n) => n !== name) : [...t, name]));

  if (failure) return <FailureNotice failure={failure} />;
  if (said) return <p role="status" className="muted pack-said">{said}</p>;
  if (!card || card.kind === "nothing") return null;
  const offering = card.kind === "offer" || card.kind === "adds";
  return (
    <section className="approval pack-card" aria-label="Suggested packs">
      <p>{card.words}</p>
      {card.kind === "offer" ? (
        <ul className="module-list">
          {card.modules.map((m) => (
            <li key={m.name}>
              <label>
                <input type="checkbox" checked={ticked.includes(m.name)} disabled={busy} onChange={() => toggle(m.name)} /> {m.title}
              </label>
              <p className="muted">{m.about}</p>
            </li>
          ))}
        </ul>
      ) : card.kind === "adds" ? (
        <p className="muted">{card.modules[0]?.about}</p>
      ) : null}
      {offering ? (
        <>
          <button type="button" disabled={busy || ticked.length === 0} onClick={accept}>
            {card.kind === "adds" ? "Add it" : "Use these"}
          </button>
          <button type="button" disabled={busy} onClick={decline}>
            No thanks
          </button>
        </>
      ) : (
        <button type="button" disabled={busy} onClick={decline}>
          OK
        </button>
      )}
    </section>
  );
}
