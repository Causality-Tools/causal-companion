import type { AnswerView, CitationView, Ending, Failure, TurnFrame } from "../bindings";
import { Answer } from "./Answer";
import { FailureNotice } from "./FailureNotice";
import { HowMade } from "./HowMade";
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
};

export type TurnEvents = {
  onOpenCitation: (citation: CitationView) => void;
  onAskAgainInFull: () => void;
  onApprove: (effect: number) => void;
  onDeny: (effect: number) => void;
};

export function Turn({ turn, ...events }: { turn: TurnView } & TurnEvents) {
  return (
    <article className="turn" aria-label={`Turn: ${turn.question}`}>
      <p className="question">
        <span className="who">You</span>
        {turn.question}
      </p>
      <StepList frames={turn.frames} onApprove={events.onApprove} onDeny={events.onDeny} />
      {turn.answer ? (
        <>
          <Answer answer={turn.answer} onOpenCitation={events.onOpenCitation} onAskAgainInFull={events.onAskAgainInFull} />
          <HowMade
            answer={turn.answer}
            frames={turn.frames}
            onOpenCitation={events.onOpenCitation}
            onAskAgainInFull={events.onAskAgainInFull}
          />
        </>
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
};

/** The chat thread: each turn in order, or the empty state. */
export function Thread({ turns, empty = "Choose a folder to start a project.", onOpenCitation, onAskAgainInFull, onApprove, onDeny }: ThreadProps) {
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
        />
      ))}
    </div>
  );
}
