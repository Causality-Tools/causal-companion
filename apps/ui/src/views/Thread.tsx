import { useEffect, useRef, useState } from "react";
import type {
  AnswerView,
  CitationView,
  Ending,
  Failure,
  ImprovedView,
  KindView,
  RememberedView,
  SkillAskedView,
  TurnFrame,
  UndoneView,
} from "../bindings";
import { Answer, type InsertInto } from "./Answer";
import { FailureNotice } from "./FailureNotice";
import { HowMade } from "./HowMade";
import { Improved } from "./Improved";
import { ChangedFiles, StepList } from "./StepList";

/** One turn as the thread draws it: the person's question, the step list, the delivery once there is one. */
export type TurnView = {
  question: string;
  frames: TurnFrame[];
  answer: AnswerView | null;
  /** How the turn ended, in the core's words, once it has. */
  ending?: { ending: Ending; words: string } | null;
  /** The failure the ask came back with, shown in place. */
  failure?: Failure | null;
  /** Its turn in the project's chat, once kept (S028). */
  id?: number;
  /** The turn it follows, or none on a line's first. */
  parent?: number | null;
  /** The turns sharing its parent, itself among them: its branches. */
  siblings?: number[];
  /**
   * The stage its improve pass is at, in the core's words, while this view runs one (S101), with the pass's
   * estimate from this answer's own meter once the core has said it.
   */
  improving?: { words: string; estimate?: string | null } | null;
  /**
   * Its improve pass as the core keeps it (S101): what it came to, with the chosen output to draw beside the
   * answer; or, read back while it still runs, the stage it is at.
   */
  improved?: ImprovedView | null;
  /** What its question taught the person's profile (S104), each drawn as "Remembered: …" with Undo. */
  remembered?: RememberedView[];
  /** Why something heard in its question was not remembered, in the core's words. */
  notRemembered?: string | null;
  /** The skill its question started (S253): shown in words, with what was asked of it, never as `/name`. */
  skill?: SkillAskedView | null;
  /** What became of the Companion's change to the open document (S195, S196), in words. */
  applied?: string | null;
  /** When a scheduled task asked it (S114), the core's words: "Scheduled", or "Scheduled, ran late". */
  scheduled?: string | null;
  /** The turn a search hit opened the chat at (S115): highlighted, and scrolled to. */
  found?: boolean;
};

export type TurnEvents = {
  onOpenCitation: (citation: CitationView) => void;
  /** Putting an answer into the Working Document, when one is open (S166). */
  insert?: InsertInto;
  /** Writing an answer as a Word document into the outputs folder (S086). */
  create?: (answer: AnswerView) => Promise<string | null>;
  onAskAgainInFull: () => void;
  onApprove: (effect: number) => void;
  onDeny: (effect: number) => void;
  /** Undoes a change the agent made to a file, by its number (S070). */
  undoChange?: (change: number) => Promise<UndoneView>;
  /** Sends the question edited, after the turn's parent: a branch (S028). None while a question runs. */
  onEdit?: (question: string) => void;
  /** The kinds a task can be, for "Ask again as…" (S184). */
  kinds?: KindView[];
  /** Asks the turn's question again as another kind; none while a question runs (S184). */
  onAskAs?: (kind: string) => void;
  /** Shows the line through another of the turn's branches. */
  onBranch?: (turn: number) => void;
  /** Stops the turn's improve pass: its own Stop, not the question's (S101). */
  onStopImproving?: () => void;
  /** Undoes one thing the turn taught the profile, through the core; gives the failure when it could not (S104). */
  onUndoRemembered?: (id: number) => Promise<Failure | null>;
  /** A step of this turn's run opened from the graph's work view (S061). */
  openAt?: { step: number; n: number } | null;
  /** Opens a Wiki page a step read, in the Wiki view (S062). */
  onOpenCodexPage?: (path: string) => void;
};

/**
 * What a turn's question taught the person's profile (S104): each change as "Remembered: …" with Undo, which
 * the core applies to that change alone; undone, the line says so. It steers answers from the next question.
 */
function Remembered({
  items,
  note,
  onUndo,
}: {
  items: RememberedView[];
  note: string | null;
  onUndo?: (id: number) => Promise<Failure | null>;
}) {
  const [undone, setUndone] = useState<number[]>([]);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<Failure | null>(null);
  if (items.length === 0 && !note) return null;
  const undo = (id: number) => {
    if (!onUndo) return;
    setBusy(true);
    setFailure(null);
    void onUndo(id)
      .then((f) => (f ? setFailure(f) : setUndone((u) => [...u, id])))
      .finally(() => setBusy(false));
  };
  return (
    <div className="remembered" aria-label="Remembered about you">
      {items.map((r) =>
        undone.includes(r.id) ? (
          <p key={r.id} role="status" className="muted small">
            Undone. It is not remembered: {r.words}.
          </p>
        ) : (
          <p key={r.id} role="status" className="small">
            Remembered: {r.words}.
            {onUndo ? (
              <button type="button" className="link" disabled={busy} onClick={() => undo(r.id)}>
                Undo
              </button>
            ) : null}
          </p>
        ),
      )}
      {note ? (
        <p role="note" className="muted small">
          {note}
        </p>
      ) : null}
      {failure ? <FailureNotice failure={failure} /> : null}
    </div>
  );
}

export function Turn({ turn, ...events }: { turn: TurnView } & TurnEvents) {
  const [editing, setEditing] = useState<string | null>(null);
  const branches = turn.siblings ?? [];
  const at = turn.id === undefined ? -1 : branches.indexOf(turn.id);
  // A pass still running: the one this view started, or one the chat handed back as running, as after a
  // branch was shown or the project reopened. Either is drawn with its stage, its estimate and its own Stop.
  const pass = turn.improved ?? null;
  const live = turn.improving ?? (pass?.ending === "running" ? { words: pass.words, estimate: pass.estimate } : null);
  // The turn a search hit opened the chat at is scrolled to (S115).
  const found = useRef<HTMLElement | null>(null);
  useEffect(() => {
    if (turn.found) found.current?.scrollIntoView?.({ block: "center" });
  }, [turn.found]);
  // A question just asked is scrolled to, so the person sees it and its steps as they come, not the last answer.
  const asked = !turn.answer && turn.id === undefined;
  useEffect(() => {
    if (asked) found.current?.scrollIntoView?.({ block: "start", behavior: "smooth" });
  }, [asked, turn.question]);
  return (
    <article
      ref={found}
      className={turn.found ? "turn found" : "turn"}
      aria-label={`Turn: ${turn.skill ? `${turn.skill.words} ${turn.skill.asked}`.trim() : turn.question}`}
      aria-current={turn.found ? "true" : undefined}
    >
      {editing !== null && events.onEdit ? (
        <form
          className="question edit"
          aria-label="Edit your question"
          onSubmit={(e) => {
            e.preventDefault();
            events.onEdit?.(editing);
            setEditing(null);
          }}
        >
          <textarea aria-label="Your question, edited" value={editing} onChange={(e) => setEditing(e.target.value)} rows={2} />
          <div className="form-buttons">
            <button type="submit" disabled={editing.trim() === "" && !turn.skill}>
              Send
            </button>
            <button type="button" onClick={() => setEditing(null)}>
              Cancel
            </button>
          </div>
        </form>
      ) : (
        <p className="question">
          <span className="who">{turn.scheduled ? "Scheduled task" : "You"}</span>
          {turn.scheduled ? <span className="tag scheduled">{turn.scheduled}</span> : null}
          {turn.skill ? (
            <>
              <span className="tag skill">{turn.skill.installed ? turn.skill.words : `${turn.skill.words} (no longer installed)`}</span>
              {turn.skill.asked}
            </>
          ) : (
            turn.question
          )}
          {turn.id !== undefined && events.onEdit ? (
            <button type="button" className="link" onClick={() => setEditing(turn.skill ? turn.skill.asked : turn.question)}>
              Change question
            </button>
          ) : null}
        </p>
      )}
      {branches.length > 1 && at >= 0 && events.onBranch ? (
        <nav className="branches" aria-label="Branches">
          <button type="button" aria-label="Earlier branch" disabled={at === 0} onClick={() => events.onBranch?.(branches[at - 1])}>
            ‹
          </button>
          <span>
            {at + 1} of {branches.length}
          </span>
          <button
            type="button"
            aria-label="Later branch"
            disabled={at === branches.length - 1}
            onClick={() => events.onBranch?.(branches[at + 1])}
          >
            ›
          </button>
        </nav>
      ) : null}
      {/* A turn read back from the chat has an answer and no steps: its list would only say "Starting". */}
      {turn.frames.length > 0 || !turn.answer || events.openAt ? (
        <StepList
          frames={turn.frames}
          onApprove={events.onApprove}
          onDeny={events.onDeny}
          onUndo={events.undoChange}
          openAt={events.openAt}
          headline={turn.answer?.headline}
          onOpenCodexPage={events.onOpenCodexPage}
        />
      ) : null}
      {turn.answer ? (
        <>
          <Answer
            answer={turn.answer}
            onOpenCitation={events.onOpenCitation}
            onAskAgainInFull={events.onAskAgainInFull}
            insert={events.insert}
            create={events.create}
          />
          {/* What the turn changed in the person's files, in view without unfolding the steps (S353). */}
          <ChangedFiles frames={turn.frames} onUndo={events.undoChange} />
          <HowMade
            answer={turn.answer}
            frames={turn.frames}
            onOpenCitation={events.onOpenCitation}
            onAskAgainInFull={events.onAskAgainInFull}
          />
          {turn.applied ? (
            <p role="status" className="applied">
              {turn.applied}
            </p>
          ) : null}
          {events.onAskAs && events.kinds && events.kinds.length > 0 ? (
            <label className="ask-as muted small">
              Ask again as{" "}
              <select
                aria-label="Ask again as"
                value=""
                onChange={(e) => {
                  if (e.target.value) events.onAskAs?.(e.target.value);
                }}
              >
                <option value="">another kind…</option>
                {events.kinds
                  .filter((k) => k.key !== turn.answer?.kind?.key)
                  .map((k) => (
                    <option key={k.key} value={k.key}>
                      {k.words}
                    </option>
                  ))}
              </select>
            </label>
          ) : null}
        </>
      ) : null}
      {live ? (
        <>
          <p role="status" className="improving" aria-label="Improving the harness">
            Improving the harness with this task. {live.words}
            {events.onStopImproving ? (
              <button type="button" onClick={events.onStopImproving}>
                Stop improving
              </button>
            ) : null}
          </p>
          {live.estimate ? (
            <p role="note" className="improve-estimate" aria-label="What this pass is expected to cost">
              {live.estimate}
            </p>
          ) : null}
        </>
      ) : pass ? (
        <Improved pass={pass} onOpenCitation={events.onOpenCitation} />
      ) : null}
      <Remembered items={turn.remembered ?? []} note={turn.notRemembered ?? null} onUndo={events.onUndoRemembered} />
      {turn.ending && turn.ending.ending !== "delivered" ? (
        <p role="status" className={`turn-ending ${turn.ending.ending}`}>
          {turn.ending.words}
        </p>
      ) : null}
      {turn.failure ? <FailureNotice failure={turn.failure} /> : null}
    </article>
  );
}

export type ThreadProps = {
  turns: TurnView[];
  /** What the thread says before its first turn. */
  empty?: string;
  onOpenCitation: (turn: number, citation: CitationView) => void;
  onAskAgainInFull: (turn: number) => void;
  onApprove: (turn: number, effect: number) => void;
  onDeny: (turn: number, effect: number) => void;
  /** Putting an answer into the Working Document, when one is open (S166). */
  insert?: InsertInto;
  /** Writing an answer as a Word document into the outputs folder (S086). */
  create?: (answer: AnswerView) => Promise<string | null>;
  /** Undoes a change the agent made to a file, by its number (S070). */
  undoChange?: (change: number) => Promise<UndoneView>;
  /** Sends a turn's question edited, as a branch; none while a question runs (S028). */
  onEdit?: (turn: number, question: string) => void;
  /** The kinds a task can be, for "Ask again as…" (S184). */
  kinds?: KindView[];
  /** Asks a turn's question again as another kind (S184). */
  onAskAs?: (turn: number, kind: string) => void;
  /** Shows the line through another branch of a turn. */
  onBranch?: (turn: number, to: number) => void;
  /** Stops a turn's improve pass (S101). */
  onStopImproving?: (turn: number) => void;
  /** Undoes one thing a turn taught the person's profile (S104). */
  onUndoRemembered?: (id: number) => Promise<Failure | null>;
  /** A step opened from the graph's work view (S061): the turn whose answer is of that run opens its step list there. */
  openStep?: { run: string; step: number; n: number } | null;
  /** Opens a Wiki page a step read, in the Wiki view (S062). */
  onOpenCodexPage?: (path: string) => void;
};

/** The chat thread: each turn in order, or the empty state. */
export function Thread({
  turns,
  empty = "Choose a folder to start a project.",
  onOpenCitation,
  onAskAgainInFull,
  onApprove,
  onDeny,
  insert,
  create,
  undoChange,
  onEdit,
  kinds,
  onAskAs,
  onBranch,
  onStopImproving,
  onUndoRemembered,
  openStep,
  onOpenCodexPage,
}: ThreadProps) {
  if (turns.length === 0) return <p className="empty thread-empty">{empty}</p>;
  return (
    <div className="turns">
      {turns.map((t, i) => (
        <Turn
          key={i}
          turn={t}
          onOpenCitation={(c) => onOpenCitation(i, c)}
          onAskAgainInFull={() => onAskAgainInFull(i)}
          onApprove={(e) => onApprove(i, e)}
          onDeny={(e) => onDeny(i, e)}
          insert={insert}
          create={create}
          undoChange={undoChange}
          onEdit={onEdit ? (q) => onEdit(i, q) : undefined}
          kinds={kinds}
          onAskAs={onAskAs ? (k) => onAskAs(i, k) : undefined}
          onBranch={onBranch ? (to) => onBranch(i, to) : undefined}
          onStopImproving={onStopImproving ? () => onStopImproving(i) : undefined}
          onUndoRemembered={onUndoRemembered}
          openAt={openStep && t.answer?.run === openStep.run ? { step: openStep.step, n: openStep.n } : null}
          onOpenCodexPage={onOpenCodexPage}
        />
      ))}
    </div>
  );
}
