import { useState } from "react";
import type { AnswerView, CitationView, Ending, Failure, ImprovedView, TurnFrame, UndoneView } from "../bindings";
import { Answer, type InsertInto } from "./Answer";
import { FailureNotice } from "./FailureNotice";
import { HowMade } from "./HowMade";
import { Improved } from "./Improved";
import { StepList } from "./StepList";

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
  /** Shows the line through another of the turn's branches. */
  onBranch?: (turn: number) => void;
  /** Stops the turn's improve pass: its own Stop, not the question's (S101). */
  onStopImproving?: () => void;
};

export function Turn({ turn, ...events }: { turn: TurnView } & TurnEvents) {
  const [editing, setEditing] = useState<string | null>(null);
  const branches = turn.siblings ?? [];
  const at = turn.id === undefined ? -1 : branches.indexOf(turn.id);
  // A pass still running: the one this view started, or one the chat handed back as running, as after a
  // branch was shown or the project reopened. Either is drawn with its stage, its estimate and its own Stop.
  const pass = turn.improved ?? null;
  const live = turn.improving ?? (pass?.ending === "running" ? { words: pass.words, estimate: pass.estimate } : null);
  return (
    <article className="turn" aria-label={`Turn: ${turn.question}`}>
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
            <button type="submit" disabled={editing.trim() === ""}>
              Send
            </button>
            <button type="button" onClick={() => setEditing(null)}>
              Cancel
            </button>
          </div>
        </form>
      ) : (
        <p className="question">
          <span className="who">You</span>
          {turn.question}
          {turn.id !== undefined && events.onEdit ? (
            <button type="button" className="link" onClick={() => setEditing(turn.question)}>
              Edit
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
      <StepList frames={turn.frames} onApprove={events.onApprove} onDeny={events.onDeny} onUndo={events.undoChange} />
      {turn.answer ? (
        <>
          <Answer
            answer={turn.answer}
            onOpenCitation={events.onOpenCitation}
            onAskAgainInFull={events.onAskAgainInFull}
            insert={events.insert}
            create={events.create}
          />
          <HowMade
            answer={turn.answer}
            frames={turn.frames}
            onOpenCitation={events.onOpenCitation}
            onAskAgainInFull={events.onAskAgainInFull}
          />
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
  /** Shows the line through another branch of a turn. */
  onBranch?: (turn: number, to: number) => void;
  /** Stops a turn's improve pass (S101). */
  onStopImproving?: (turn: number) => void;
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
  onBranch,
  onStopImproving,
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
          onBranch={onBranch ? (to) => onBranch(i, to) : undefined}
          onStopImproving={onStopImproving ? () => onStopImproving(i) : undefined}
        />
      ))}
    </div>
  );
}
