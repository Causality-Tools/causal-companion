import { useEffect, useState, type FormEvent } from "react";
import { Channel, commands, type CitationView, type Failure, type TurnFrame } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";
import { Thread, type TurnView } from "./Thread";
import type { InsertInto } from "./Answer";

export type ProjectChatProps = {
  project: string;
  name: string;
  /** The question last asked in this project during this session, if the window still knows it. */
  lastQuestion: string | null;
  onAsked: (question: string) => void;
  onOpenCitation: (citation: CitationView) => void;
  /** Putting an answer into the Working Document, when one is open in the editor (S166). */
  insert?: InsertInto;
};

/** The selected project's chat: the last answer reopened, then each question asked, streamed and delivered. */
export function ProjectChat({ project, name, lastQuestion, onAsked, onOpenCitation, insert }: ProjectChatProps) {
  const [turns, setTurns] = useState<TurnView[]>([]);
  const [question, setQuestion] = useState("");
  const [running, setRunning] = useState(false);
  const [reopenFailure, setReopenFailure] = useState<Failure | null>(null);

  useEffect(() => {
    let live = true;
    commands
      .lastAnswer(project)
      .then((r) => {
        if (!live) return;
        if (r.status === "error") return setReopenFailure(r.error);
        const answer = r.data;
        if (answer)
          setTurns((ts) => (ts.length > 0 ? ts : [{ question: lastQuestion ?? "Your last question", frames: [], answer }]));
      })
      .catch((e: unknown) => live && setReopenFailure(notAnswering("The last answer could not be reopened", e)));
    return () => {
      live = false;
    };
    // The question the window remembers is read once, when the project's chat opens.
  }, [project]);

  const updateLast = (change: (t: TurnView) => TurnView) =>
    setTurns((ts) => ts.map((t, i) => (i === ts.length - 1 ? change(t) : t)));

  const ask = (e: FormEvent) => {
    e.preventDefault();
    const q = question;
    setQuestion("");
    setRunning(true);
    onAsked(q);
    setTurns((ts) => [...ts, { question: q, frames: [], answer: null }]);
    const channel = new Channel<TurnFrame>();
    channel.onmessage = (f) => updateLast((t) => ({ ...t, frames: [...t.frames, f] }));
    commands
      .ask(project, q, channel)
      .then((r) =>
        updateLast((t) =>
          r.status === "ok"
            ? { ...t, answer: r.data.answer ?? null, ending: { ending: r.data.ending, words: r.data.words } }
            : { ...t, failure: r.error },
        ),
      )
      .catch((err: unknown) => updateLast((t) => ({ ...t, failure: notAnswering("The question could not be asked", err) })))
      .finally(() => setRunning(false));
  };
  const stop = () => void commands.cancelAsk(project);
  const ignore = () => undefined;

  return (
    <div className="chat">
      {reopenFailure ? <FailureNotice failure={reopenFailure} /> : null}
      <Thread
        turns={turns}
        empty={`Ask a question about ${name}.`}
        onOpenCitation={(_, c) => onOpenCitation(c)}
        onAskAgainInFull={ignore}
        onApprove={ignore}
        onDeny={ignore}
        insert={insert}
      />
      <form className="ask" aria-label="Ask" onSubmit={ask}>
        <textarea
          aria-label="Your question"
          value={question}
          onChange={(e) => setQuestion(e.target.value)}
          placeholder="Ask about this project's documents"
          rows={2}
        />
        {running ? (
          <button type="button" onClick={stop}>
            Stop
          </button>
        ) : null}
        <button type="submit" disabled={running || question.trim() === ""}>
          Ask
        </button>
      </form>
    </div>
  );
}
