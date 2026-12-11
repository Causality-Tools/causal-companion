import { useEffect, useRef, useState, type FormEvent } from "react";
import {
  Channel,
  commands,
  events,
  type AngleView,
  type CitationView,
  type DocumentTypeView_Serialize,
  type Failure,
  type ImproveEstimateView,
  type ImproveFrame,
  type KindView,
  type OpenFileView,
  type StartSkillView,
  type TurnFrame,
  type WrittenView,
} from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";
import { Thread, type TurnView } from "./Thread";
import { Perspectives, completions, typingHandle } from "./Perspectives";
import type { InsertInto } from "./Answer";

/** The Word document open at the centre, as a turn reads it and the Companion changes it (S194, S195, S196). */
export type OpenDocument = {
  /** Its name, and the text selected now, for what the composer says the turn reads. */
  name: string;
  selection: string;
  /** The selection's words changed while the person was away from the page, so none is read (S255). */
  selectionChanged?: boolean;
  /** The open file as a turn is told it; null while the editor is not ready. */
  read: () => OpenFileView | null;
  /** Puts the Companion's change in as tracked changes, a copy of the file kept first; the words say what happened. */
  apply: (written: WrittenView, how: { edit: string } | "section" | "review", why: string) => Promise<string>;
};

export type ProjectChatProps = {
  /** The Word document open at the centre, when one is (S194). */
  document?: OpenDocument;
  /** A skill to start as the chat opens, for a project just made to start it (S224). */
  startWith?: StartSkillView;
  /** Told each time a turn ends, so the pane reads what it changed again (S226). */
  onAnswered?: () => void;
  /** Writes a draft as a new Working Document and opens it at the centre (S222); the words say what happened. */
  onDraftDocument?: (run: string, docType: string | null) => Promise<string>;
  project: string;
  name: string;
  /** The question last asked in this project during this session, if the window still knows it. */
  lastQuestion: string | null;
  onAsked: (question: string) => void;
  onOpenCitation: (citation: CitationView) => void;
  /** Putting an answer into the Working Document, when one is open in the editor (S166). */
  insert?: InsertInto;
  /**
   * A turn to open the chat at, highlighted (S115): a search hit's. `seq` counts the times one was chosen, so
   * choosing the same hit again opens it again.
   */
  at?: { turn: number; seq: number } | null;
  /**
   * A step opened from the graph's work view (S061): the turn of that run opens its step list there, or the chat says
   * the turn is not in the line shown. `n` changes with each opening.
   */
  openStep?: { run: string; step: number; n: number } | null;
  /** Opens a Wiki page a step read, in the Wiki view (S062). */
  onOpenCodexPage?: (path: string) => void;
};

/**
 * The selected project's chat (S028): the line of its newest turn reopened, then each question asked after
 * it, streamed and delivered. Editing an earlier question sends it after that turn's parent, a branch; both
 * lines stay, and a turn with branches moves between them. A project asked before chats were kept reopens
 * its last answer.
 *
 * By the composer, "Improve the harness with this task" (S101), with what a pass would cost if this answer
 * costs what the last one did, in the core's words. Ticked, the question is answered as usual; then the core's
 * improve pass starts on that answer, with its estimate from that answer's own meter and a Stop of its own,
 * and what it chose is drawn beside the answer, never in its place. A pass the chat hands back as still
 * running, as after a branch was shown or the project reopened, is drawn the same and read again until it ends.
 */

/** How often a pass handed back as running is read again. */
const PASS_EVERY_MS = 2000;

export function ProjectChat({ project, name, lastQuestion, onAsked, onOpenCitation, insert, at, openStep, onOpenCodexPage, document: openDoc, startWith, onDraftDocument, onAnswered }: ProjectChatProps) {
  const [turns, setTurns] = useState<TurnView[]>([]);
  const [question, setQuestion] = useState("");
  const [running, setRunning] = useState(false);
  const [reopenFailure, setReopenFailure] = useState<Failure | null>(null);
  const [added, setAdded] = useState<string[]>([]);
  const [improve, setImprove] = useState(false);
  // The kinds a task can be, from the core, and the one chosen for the next question (S184): none chosen
  // lets the Companion decide.
  const [kinds, setKinds] = useState<KindView[]>([]);
  const [kind, setKind] = useState("");
  // The skills in the box, each a way to start a piece of work (S220).
  const [starts, setStarts] = useState<StartSkillView[]>([]);
  useEffect(() => {
    let live = true;
    void Promise.resolve(commands.taskKinds?.())
      .then((k) => live && Array.isArray(k) && setKinds(k))
      .catch(() => undefined);
    void Promise.resolve(commands.startSkills?.())
      .then((r) => live && r?.status === "ok" && setStarts(r.data))
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, []);
  // Starting a skill (S220): its kind is chosen, which the person can change, and the composer says it is
  // started and what to give it, in words (S253). The question is sent using it by name; the person never
  // reads or types that name.
  const [started, setStarted] = useState<StartSkillView | null>(null);
  const start = (s: StartSkillView) => {
    setKind(s.kind.key);
    setStarted(s);
    composer.current?.querySelector("textarea")?.focus();
  };
  // A project made to start a skill opens with it started (S224), each time it opens until a question is
  // asked in it (S253): the core says which, a moment after the chat opens.
  useEffect(() => {
    if (startWith) start(startWith);
  }, [startWith?.name]);
  const [estimate, setEstimate] = useState<ImproveEstimateView | null>(null);
  const composer = useRef<HTMLFormElement | null>(null);
  // The project's perspectives as the picker read them, and where the caret is, for @ completion (S119).
  const [held, setHeld] = useState<AngleView[]>([]);
  const [caret, setCaret] = useState(0);
  const typing = typingHandle(question, caret);
  const offered = typing ? completions(held, typing.typed) : [];
  const complete = (a: AngleView) => {
    if (!typing) return;
    const end = typing.start + 1 + typing.typed.length;
    const next = `${question.slice(0, typing.start)}${a.handle} ${question.slice(end).replace(/^\s+/, "")}`;
    setQuestion(next);
    setCaret(typing.start + a.handle.length + 1);
  };
  // The project shown now: a reply that comes back for another is dropped.
  const shown = useRef(project);
  // The project's document types a Word document can be written as, and the one chosen here (S120):
  // none chosen writes in the default template.
  const [wordTypes, setWordTypes] = useState<DocumentTypeView_Serialize[]>([]);
  const [writeAs, setWriteAs] = useState("");
  useEffect(() => {
    let live = true;
    setWordTypes([]);
    setWriteAs("");
    commands
      .documentTypes(project)
      .then((r) => {
        if (live && r.status === "ok") setWordTypes(r.data.held.filter((t) => t.writes !== "powerpoint"));
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [project]);

  // A file dropped from the Finder onto the composer becomes one of the project's documents (S028): the core
  // holds the drop and asks before copying it in. A drop anywhere else is another view's.
  useEffect(() => {
    let gone = false;
    const stop = events.foldersDropped.listen((e) => {
      if (gone) return;
      const { x, y } = e.payload;
      if (x === null || y === null) return;
      const at = document.elementFromPoint(x, y);
      if (!at || !composer.current?.contains(at)) return;
      commands
        .addDroppedDocuments(project, e.payload.id)
        .then((r) => (r.status === "ok" ? setAdded(r.data) : setReopenFailure(r.error)))
        .catch((err: unknown) => setReopenFailure(notAnswering("The dropped file could not be added", err)));
    });
    return () => {
      gone = true;
      void stop.then((unlisten) => unlisten()).catch(() => undefined);
    };
  }, [project]);

  const line = (through: number | null) =>
    commands.chat(project, through).then((r) => {
      if (r.status === "error") {
        setReopenFailure(r.error);
        return null;
      }
      return r.data.map(
        (t): TurnView => ({
          id: t.id,
          parent: t.parent ?? null,
          question: t.question,
          frames: [],
          answer: t.answer ?? null,
          siblings: t.siblings,
          skill: t.skill ?? null,
          improved: t.improved ?? null,
          remembered: t.remembered ?? [],
          scheduled: t.scheduled ?? null,
        }),
      );
    });

  useEffect(() => {
    let live = true;
    line(null)
      .then((shown) => {
        if (!live || shown === null) return;
        if (shown.length > 0) return setTurns((ts) => (ts.length > 0 ? ts : shown));
        return commands.lastAnswer(project).then((r) => {
          if (!live) return;
          if (r.status === "error") return setReopenFailure(r.error);
          const answer = r.data;
          if (answer)
            setTurns((ts) => (ts.length > 0 ? ts : [{ question: lastQuestion ?? "Your last question", frames: [], answer }]));
        });
      })
      .catch((e: unknown) => live && setReopenFailure(notAnswering("The chat could not be reopened", e)));
    return () => {
      live = false;
    };
    // The question the window remembers is read once, when the project's chat opens.
  }, [project]);

  // A search hit's turn (S115): the line through it, from the core, with that turn highlighted.
  useEffect(() => {
    if (!at) return;
    let live = true;
    line(at.turn)
      .then((shown) => {
        if (!live || shown === null) return;
        setTurns(shown.map((t) => (t.id === at.turn ? { ...t, found: true } : t)));
      })
      .catch((e: unknown) => live && setReopenFailure(notAnswering("The chat could not be opened at that turn", e)));
    return () => {
      live = false;
    };
    // Each choice of a hit, once.
  }, [at?.seq, at?.turn]);

  // What ticking the box would cost, from the core: read when the chat opens and after each answer.
  const readEstimate = () =>
    commands
      .improveEstimate(project)
      .then((r) => shown.current === project && setEstimate(r.status === "ok" ? r.data : null))
      .catch(() => shown.current === project && setEstimate(null));
  useEffect(() => {
    shown.current = project;
    setImprove(false);
    setEstimate(null);
    void readEstimate();
    // Read again for each project.
  }, [project]);

  // A run is known within its project: nothing is drawn for a pass of a project no longer shown.
  const updateRun = (run: string, change: (t: TurnView) => TurnView) =>
    shown.current === project && setTurns((ts) => ts.map((t) => (t.answer?.run === run ? change(t) : t)));

  /** Starts the core's improve pass on the answer of `run`; each stage is drawn under that answer. */
  const improveOn = (run: string) => {
    updateRun(run, (t) => ({ ...t, improving: { words: "Starting." }, improved: null }));
    const channel = new Channel<ImproveFrame>();
    channel.onmessage = (f) => updateRun(run, (t) => ({ ...t, improving: { words: `${f.words}.`, estimate: f.estimate } }));
    commands
      .improve(project, run, channel)
      .then((r) =>
        updateRun(run, (t) =>
          r.status === "ok" ? { ...t, improving: null, improved: r.data } : { ...t, improving: null, failure: r.error },
        ),
      )
      .catch((err: unknown) =>
        updateRun(run, (t) => ({ ...t, improving: null, failure: notAnswering("The improve pass could not be run", err) })),
      )
      .finally(() => void readEstimate());
  };

  // A pass the chat handed back as running is not one this view is listening to: it is read again until the
  // core says how it ended. One this view started is drawn from its own frames instead.
  const awaited = turns.some((t) => t.improving == null && t.improved?.ending === "running");
  const through = turns.length > 0 ? (turns[turns.length - 1].id ?? null) : null;
  useEffect(() => {
    if (!awaited) return;
    let stopped = false;
    let next: ReturnType<typeof setTimeout> | undefined;
    const again = () => {
      if (!stopped) next = setTimeout(read, PASS_EVERY_MS);
    };
    const read = () =>
      void commands
        .chat(project, through)
        .then((r) => {
          if (stopped || r.status !== "ok") return;
          setTurns((ts) =>
            ts.map((t) => {
              const now = r.data.find((s) => s.id === t.id);
              return now && t.improving == null && t.improved?.ending === "running" ? { ...t, improved: now.improved ?? null } : t;
            }),
          );
        })
        .catch(() => undefined)
        .then(again);
    again();
    return () => {
      stopped = true;
      clearTimeout(next);
    };
  }, [awaited, project, through]);

  const updateLast = (change: (t: TurnView) => TurnView) =>
    setTurns((ts) => ts.map((t, i) => (i === ts.length - 1 ? change(t) : t)));

  /** Asks `q` after the turn `after`, the shown line cut to `before` turns first. */
  const send = (
    q: string,
    after: number | null,
    before: TurnView[],
    as: string | null = kind === "" ? null : kind,
    skill: TurnView["skill"] = null,
  ) => {
    // The box is for this question: read now, and unticked for the next.
    const improving = improve;
    setImprove(false);
    setRunning(true);
    onAsked(q);
    setTurns([...before, { question: q, frames: [], answer: null, parent: after, skill }]);
    const channel = new Channel<TurnFrame>();
    channel.onmessage = (f) => updateLast((t) => ({ ...t, frames: [...t.frames, f] }));
    // The open file as it is now (S194): the turn reads it, and the Companion's change goes back into it.
    const open = openDoc?.read() ?? null;
    commands
      .ask(project, q, after, as, open, channel)
      .then((r) => {
        if (r.status !== "ok") return updateLast((t) => ({ ...t, failure: r.error }));
        // An edit or a draft asked on the open document goes into it, tracked: the request is the yes (S190).
        // Not one whose run asked to change something with a tool, a file of the folder most often: what it
        // wrote says what was done there, and the open document is left as it is (S350).
        const written = r.data.answer?.written;
        const key = r.data.answer?.kind?.key;
        if (written?.acted) {
          // Nothing to put in, and nothing said of the document.
        } else if (open && openDoc && written && (key === "edit" || key === "draft")) {
          const why = `Asked: "${q.trim()}". ${written.label}.`;
          void openDoc
            .apply(written, key === "edit" ? (written.changes.length > 0 ? "review" : { edit: open.selection }) : "section", why)
            .catch(() => "The change could not be made, so the document is as it was.")
            .then((applied) => updateLast((t) => ({ ...t, applied })));
        } else if (!open && onDraftDocument && written && key === "draft" && written.sections.length > 0 && r.data.answer?.run) {
          // With no document open, a draft is a new Word document in the Working Folder, opened (S222).
          void onDraftDocument(r.data.answer.run, writeAs === "" ? null : writeAs)
            .catch(() => "The draft could not be written as a document.")
            .then((applied) => updateLast((t) => ({ ...t, applied })));
        }
        updateLast((t) => ({
          ...t,
          id: r.data.turn,
          answer: r.data.answer ?? null,
          ending: { ending: r.data.ending, words: r.data.words },
          remembered: r.data.remembered ?? [],
          notRemembered: r.data.notRemembered ?? null,
          skill: r.data.skill ?? t.skill ?? null,
        }));
        // Its branches, now that it is one of them; the steps just watched stay.
        return line(r.data.turn)
          .then((shown) => {
            if (shown === null || shown.length === 0) return;
            setTurns((ts) => {
              const last = ts[ts.length - 1];
              return shown.map((t) => (t.id === r.data.turn && last ? { ...last, siblings: t.siblings } : t));
            });
          })
          .then(() => {
            // The answer is in the person's hands; the pass starts only now, and only on a delivery.
            if (improving && r.data.answer) improveOn(r.data.answer.run);
            else void readEstimate();
          });
      })
      .catch((err: unknown) => updateLast((t) => ({ ...t, failure: notAnswering("The question could not be asked", err) })))
      .finally(() => {
        setRunning(false);
        onAnswered?.();
      });
  };

  const ask = (e: FormEvent) => {
    e.preventDefault();
    // A started skill is used by name in what is sent (S253); the turn shows it in words.
    const q = started ? `/${started.name} ${question.trim()}`.trim() : question;
    const skill = started ? { name: started.name, words: started.words, asked: question.trim(), installed: true } : null;
    setQuestion("");
    setStarted(null);
    const tip = turns.length > 0 ? (turns[turns.length - 1].id ?? null) : null;
    send(q, tip, turns, undefined, skill);
  };
  // An edited question is a branch (S028); a turn that started a skill is sent with it again, the person
  // having changed only what was asked of it (S253).
  const edit = (i: number, q: string) => {
    const skill = turns[i].skill ?? null;
    send(skill ? `/${skill.name} ${q.trim()}`.trim() : q, turns[i].parent ?? null, turns.slice(0, i), undefined, skill ? { ...skill, asked: q.trim() } : null);
  };
  // "Ask again as…" (S184): the same question again, as the kind the person picks, beside the first.
  const askAs = (i: number, as: string) => send(turns[i].question, turns[i].parent ?? null, turns.slice(0, i + 1), as, turns[i].skill ?? null);
  const branch = (_: number, to: number) => {
    line(to)
      .then((shown) => shown && setTurns(shown))
      .catch((e: unknown) => setReopenFailure(notAnswering("The branch could not be shown", e)));
  };
  const stop = () => void commands.cancelAsk(project);
  const stopImproving = () => void commands.cancelImprove(project);
  // Undo of one thing a question taught the person's profile (S104): the core's, on that change alone.
  const undoRemembered = (id: number): Promise<Failure | null> =>
    commands
      .undoRemembered(id)
      .then((r) => (r.status === "ok" ? null : r.error))
      .catch((e: unknown) => notAnswering("It could not be undone; nothing changed", e));
  const ignore = () => undefined;

  const stepElsewhere = openStep != null && !turns.some((t) => t.answer?.run === openStep.run);

  return (
    <div className="chat">
      {reopenFailure ? <FailureNotice failure={reopenFailure} /> : null}
      {stepElsewhere ? (
        <p role="status" className="muted small">
          {`Step ${openStep.step} is of a question not in the chat shown: it may be on another branch, or asked before the chat was kept.`}
        </p>
      ) : null}
      <Thread
        turns={turns}
        empty={`Ask a question about ${name}.`}
        onOpenCitation={(_, c) => onOpenCitation(c)}
        onAskAgainInFull={ignore}
        // A class (b) call's card (S190): the answer goes to the core, which signs the approval itself.
        onApprove={(_, effect) => void commands.answerApproval(project, effect, true).catch(() => undefined)}
        onDeny={(_, effect) => void commands.answerApproval(project, effect, false).catch(() => undefined)}
        insert={insert}
        create={(a) =>
          a.run
            ? commands
                .createDocument(project, a.run, writeAs === "" ? null : writeAs)
                .then((r) => (r.status === "ok" ? r.data : r.error.message))
            : Promise.resolve(null)
        }
        undoChange={(change) =>
          commands
            .undoFileChange(project, change)
            .then((r) => (r.status === "ok" ? r.data : { restored: false, words: `${r.error.message} ${r.error.nextStep}`.trim() }))
        }
        onEdit={running ? undefined : edit}
        kinds={kinds}
        onAskAs={running ? undefined : askAs}
        onBranch={running ? undefined : branch}
        onStopImproving={stopImproving}
        onUndoRemembered={undoRemembered}
        openStep={openStep}
        onOpenCodexPage={onOpenCodexPage}
      />
      {wordTypes.length > 0 ? (
        <label className="write-as muted small">
          Write Word documents as{" "}
          <select value={writeAs} onChange={(e) => setWriteAs(e.target.value)}>
            <option value="">The default template</option>
            {wordTypes.map((t) => (
              <option key={t.id} value={t.id}>
                {t.name}
              </option>
            ))}
          </select>
        </label>
      ) : null}
      {added.length > 0 ? (
        <ul className="added-documents" role="status" aria-label="Documents added">
          {added.map((w, i) => (
            <li key={i}>{w}</li>
          ))}
        </ul>
      ) : null}
      <form className="ask" aria-label="Ask" onSubmit={ask} ref={composer}>
        {started ? (
          <p className="started-skill" aria-label="Started">
            <span className="tag skill">{started.words}</span>
            <button
              type="button"
              className="link"
              disabled={running}
              aria-label={`Do not start ${started.words}`}
              onClick={() => {
                setStarted(null);
                // Taken off by the person: the project no longer opens with it started.
                void Promise.resolve(commands.startProjectWith?.(project, null)).catch(() => undefined);
              }}
            >
              Remove
            </button>
          </p>
        ) : null}
        <textarea
          aria-label="Your question"
          value={question}
          onChange={(e) => {
            setQuestion(e.target.value);
            setCaret(e.target.selectionStart ?? e.target.value.length);
          }}
          onSelect={(e) => setCaret(e.currentTarget.selectionStart ?? 0)}
          onKeyDown={(e) => {
            if (e.key === "Tab" && offered.length > 0) {
              e.preventDefault();
              complete(offered[0]);
            }
          }}
          placeholder={started ? started.asks : "Ask about this project's documents, or type @ for a perspective"}
          rows={2}
        />
        {offered.length > 0 ? (
          <ul className="handle-completions" role="listbox" aria-label="Perspectives to address">
            {offered.map((a) => (
              <li key={a.id} role="option" aria-selected={false}>
                <button type="button" onClick={() => complete(a)}>
                  {a.handle} {a.name}
                </button>
              </li>
            ))}
          </ul>
        ) : null}
        <Perspectives
          project={project}
          question={question}
          onQuestion={(q) => {
            setQuestion(q);
            setCaret(q.length);
          }}
          disabled={running}
          onHeld={setHeld}
        />
        {running ? (
          <button type="button" onClick={stop}>
            Stop
          </button>
        ) : null}
        {starts.length > 0 && turns.length === 0 ? (
          <div className="start-skills" role="group" aria-label="Start something">
            {starts.map((s) => (
              <button key={s.name} type="button" title={s.description} disabled={running} onClick={() => start(s)}>
                {s.words}
              </button>
            ))}
          </div>
        ) : null}
        {openDoc ? (
          <p className="reads muted small" aria-label="What the turn reads">
            {`Reads ${openDoc.name}`}
            {openDoc.selection.trim()
              ? ` · the selection “${openDoc.selection.trim().slice(0, 80)}${openDoc.selection.trim().length > 80 ? "…" : ""}”`
              : openDoc.selectionChanged
                ? " · the words you selected have changed, so no selection is read"
                : ""}
          </p>
        ) : null}
        {kinds.length > 0 ? (
          <label className="kind-choice muted small">
            <span className="visually-hidden">Kind of task</span>
            <select aria-label="Kind of task" value={kind} disabled={running} onChange={(e) => setKind(e.target.value)}>
              <option value="">Let the Companion decide</option>
              {kinds.map((k) => (
                <option key={k.key} value={k.key}>
                  {k.checked ? k.words : `${k.words} (not source-checked)`}
                </option>
              ))}
            </select>
          </label>
        ) : null}
        <button type="submit" disabled={running || (question.trim() === "" && !started)}>
          Ask
        </button>
        <label className="improve-box" title={estimate?.words}>
          <input type="checkbox" checked={improve} disabled={running} onChange={(e) => setImprove(e.target.checked)} />
          Improve the harness with this task
        </label>
        {improve && estimate ? (
          <p role="note" className={estimate.over ? "improve-estimate over" : "improve-estimate"} aria-label="What improving would cost">
            {estimate.words}
          </p>
        ) : null}
      </form>
    </div>
  );
}
