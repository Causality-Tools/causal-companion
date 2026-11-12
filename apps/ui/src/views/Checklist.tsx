import { useEffect, useState } from "react";
import { commands, type ChecklistView, type Failure } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/**
 * The project's checklist in the project pane (S226): the items a skill drew from the project's documents,
 * each done or not, with its weight where the work gives one, and the progress, all as the core gives them.
 * A project with no checklist shows nothing; one the core cannot read says why here, and the pane goes on.
 */
export function Checklist({ project, refresh }: { project: string; refresh: number }) {
  const [list, setList] = useState<ChecklistView | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  useEffect(() => {
    let live = true;
    void Promise.resolve(commands.checklist?.(project))
      .then((r) => {
        if (!live || !r) return;
        if (r.status === "ok") {
          setList(r.data);
          setFailure(null);
        } else setFailure(r.error);
      })
      .catch((e: unknown) => live && setFailure(notAnswering("The checklist could not be read", e)));
    return () => {
      live = false;
    };
  }, [project, refresh]);
  if (failure)
    return (
      <section className="pane-section" aria-label="Checklist">
        <h3 className="pane-heading">Checklist</h3>
        <FailureNotice failure={failure} />
      </section>
    );
  if (!list) return null;
  return (
    <section className="pane-section checklist" aria-label="Checklist">
      <h3 className="pane-heading">
        Checklist <span className="muted small">{list.progress}</span>
      </h3>
      <ol className="checklist-items">
        {list.items.map((item, i) => (
          <li key={i} className={item.done ? "done" : undefined}>
            <span aria-hidden="true">{item.done ? "☑ " : "☐ "}</span>
            {item.title}
            {item.weight ? <span className="muted small"> · {item.weight}</span> : null}
          </li>
        ))}
      </ol>
    </section>
  );
}
