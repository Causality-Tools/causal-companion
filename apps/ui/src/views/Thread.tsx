import type { AnswerView, CitationView, TurnFrame } from "../bindings";
import { Answer } from "./Answer";
import type { MadeView } from "./awaiting-dtos";
import { HowMade } from "./HowMade";
import { StepList } from "./StepList";

/** One turn as the thread draws it: the person's question, the step list, the delivery once there is one. */
export type TurnView = {
  question: string;
  frames: TurnFrame[];
  answer: AnswerView | null;
  made: MadeView | null;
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
            made={turn.made}
            frames={turn.frames}
            onOpenCitation={events.onOpenCitation}
            onAskAgainInFull={events.onAskAgainInFull}
          />
        </>
      ) : null}
    </article>
  );
}

export type ThreadProps = {
  turns: TurnView[];
  onOpenCitation: (turn: number, citation: CitationView) => void;
  onAskAgainInFull: (turn: number) => void;
  onApprove: (turn: number, effect: number) => void;
  onDeny: (turn: number, effect: number) => void;
};

/** The chat thread: each turn in order, or the empty state. */
export function Thread({ turns, onOpenCitation, onAskAgainInFull, onApprove, onDeny }: ThreadProps) {
  if (turns.length === 0) return <p className="empty thread-empty">Choose a folder to start a project.</p>;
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
