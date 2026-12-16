import { useEffect, useRef, useState } from "react";
import type { ApprovalClassView, Ending, FileChangeView, HeadlineView, TurnFrame, UndoneView, VerificationView } from "../bindings";
import { codexPageRead, toolFailedWords, toolWords } from "./toolWords";

export type StepListProps = {
  frames: TurnFrame[];
  onApprove?: (effect: number) => void;
  onDeny?: (effect: number) => void;
  /** Undoes a change the agent made to a file, by its number: what the core did, in its words (S070). */
  onUndo?: (change: number) => Promise<UndoneView>;
  /**
   * A step opened from the graph's work view (S061), by its number in the run: the list opens there and marks it. `n`
   * changes with each opening, so the same step opened again is brought into view again.
   */
  openAt?: { step: number; n: number } | null;
  /**
   * The line under the turn's answer, once it has one (S356): the steps show the fact-by-fact check in the same
   * words, and never count the claims another way.
   */
  headline?: HeadlineView | null;
  /** Opens a Wiki page a step read, by its path, in the Wiki view (S062). */
  onOpenCodexPage?: (path: string) => void;
};

/** What one model call streams (S430), in the core's words: its thinking, then its reply's sentences. */
type Streamed = { effect: number; thinking: string; text: string };

type Row =
  | {
      kind: "step";
      key: string;
      step?: number;
      words: string;
      who: string;
      tokens: number;
      streamed: Streamed[];
      cached: boolean;
      moved?: string;
      noted?: string[];
    }
  | { kind: "divider"; key: string; words: string }
  | { kind: "tool"; key: string; effect: number; name: string; summary: string; failed?: string }
  | { kind: "approval"; key: string; effect: number; class: ApprovalClassView; words: string; waiting: boolean; notAsked?: string }
  | { kind: "change"; key: string; change: FileChangeView }
  | { kind: "verified"; key: string; verification: VerificationView }
  | { kind: "checked"; key: string; headline: HeadlineView }
  | { kind: "outcome"; key: string; ending: Ending; words: string };

const ENDING: Record<Ending, string> = {
  delivered: "Done",
  overBudget: "Stopped at its budget",
  stopped: "Stopped",
  failed: "Failed",
  needsApproval: "Waiting for your approval",
};

/** Who runs a step, in words: its role, then its model and host when it calls one. */
function who(role?: string | null, model?: string | null, host?: string | null): string {
  const runs = model ? (host ? `${model} on ${host}` : model) : "";
  return [role ? `By the ${role}` : "", runs].filter((p) => p !== "").join(" · ");
}

/** The most of a call's streamed words drawn: its latest, since the box shows only the end of them. */
const STREAMED_SHOWN = 3000;

/** A step's streamed words with one more piece, under the call it is of. */
function withPiece(streamed: Streamed[], f: Extract<TurnFrame, { kind: "token" }>): Streamed[] {
  const at = streamed.findIndex((s) => s.effect === f.effect);
  const s = streamed[at] ?? { effect: f.effect, thinking: "", text: "" };
  const part = f.thinking ? "thinking" : "text";
  // Thinking after a reply had begun is the call asked again (S140): what it said before is gone.
  const kept = f.thinking && s.text !== "" ? { ...s, thinking: "", text: "" } : s;
  const next = { ...kept, [part]: (kept[part] + f.text).slice(-STREAMED_SHOWN) };
  return at < 0 ? [...streamed, next] : streamed.map((o, i) => (i === at ? next : o));
}

/**
 * Draws the frames as rows, in the order they came. What a model streams goes under the step it streams in:
 * its tokens counted, and its words (S430), which the core has taken out of the structure they come in.
 */
function rows(frames: TurnFrame[]): Row[] {
  const out: Row[] = [];
  frames.forEach((f, i) => {
    const key = String(i);
    const last = out[out.length - 1];
    // The step that summarised the chat's earlier turns is a divider, not a step of its own (S028).
    if (f.kind === "stepStarted" && f.divider) out.push({ kind: "divider", key, words: f.words });
    else if (f.kind === "stepStarted")
      out.push({ kind: "step", key, step: f.step, words: f.words, who: who(f.role, f.model, f.host), tokens: 0, streamed: [], cached: false });
    else if (f.kind === "token" && last?.kind === "step")
      out[out.length - 1] = { ...last, tokens: last.tokens + f.tokens, streamed: withPiece(last.streamed, f) };
    else if (f.kind === "token") out.push({ kind: "step", key, words: "Writing", who: "", tokens: f.tokens, streamed: withPiece([], f), cached: false });
    else if (f.kind === "fromCache") {
      // The reply of the step that called the model came from the response cache: no model ran.
      const at = out.map((r) => r.kind).lastIndexOf("step");
      const step = out[at];
      if (step?.kind === "step") out[at] = { ...step, cached: true };
    }
    else if (f.kind === "moved") {
      // The step's model call ran on another host, because its own stopped answering (S014): said once.
      const at = out.map((r) => r.kind).lastIndexOf("step");
      const step = out[at];
      if (step?.kind === "step") out[at] = { ...step, moved: f.words };
    }
    else if (f.kind === "noted") {
      // What the step set aside to fit the model's context (S122), or that what its tool returned was
      // flagged as addressing an AI with instructions, or could not be asked about (S081).
      const at = out.map((r) => r.kind).lastIndexOf("step");
      const step = out[at];
      if (step?.kind === "step") out[at] = { ...step, noted: [...(step.noted ?? []), f.words] };
    }
    else if (f.kind === "toolCall") out.push({ kind: "tool", key, effect: f.effect, name: f.name, summary: f.summary });
    else if (f.kind === "toolFailed") {
      // A lookup that failed (S251): its own row says so, and it is never also shown as done.
      const at = out.findIndex((r) => r.kind === "tool" && r.effect === f.effect);
      const row = out[at];
      if (row?.kind === "tool") out[at] = { ...row, failed: f.why };
    }
    // An ask waits for its answer until the run goes on (S190): nothing but other asks comes after it.
    else if (f.kind === "approvalNeeded")
      out.push({ kind: "approval", key, effect: f.effect, class: f.class, words: f.words, waiting: frames.slice(i + 1).every((g) => g.kind === "approvalNeeded") });
    // An ask that was not put to the person after all (S353): its row says why, and has no buttons.
    else if (f.kind === "notAsked") {
      const at = out.findIndex((r) => r.kind === "approval" && r.effect === f.effect);
      const row = out[at];
      if (row?.kind === "approval") out[at] = { ...row, notAsked: f.words };
    }
    // A file the step's tool changed (S070): its own row, with what changed and Undo.
    else if (f.kind === "changed") out.push({ kind: "change", key, change: f.change });
    else if (f.kind === "verified") out.push({ kind: "verified", key, verification: f.verification });
    else out.push({ kind: "outcome", key, ending: f.ending, words: f.words });
  });
  return out;
}

/** The run's last line: the core's own sentence, led by how it ended only where the sentence does not say so (S250). */
export function outcomeWords(ending: Ending, words: string): string {
  const led = ENDING[ending].split(" ")[0]!;
  return words.startsWith(led) ? words : `${ENDING[ending]}: ${words}`;
}

/** The foot of an answer kept from before the core sent its own line (S249): no run of today's reaches it. */
export function verdictWords(v: VerificationView): string {
  return `Sources checked: ${v.supported} of ${v.supported + v.unsupported} backed`;
}

/**
 * The citation check, in the steps (S356): how many claims cite a passage the run was shown. Never "checked" or
 * "backed": whether each passage states its claim is the fact-by-fact check, worded by the answer's foot.
 */
export function citedWords(v: VerificationView): string {
  const all = v.supported + v.unsupported;
  return `Sources cited: ${v.supported} of ${all} ${all === 1 ? "claim" : "claims"} ${v.supported === 1 ? "cites" : "cite"} a passage the run was shown`;
}

/**
 * The rows with the answer's foot among them (S356), so the steps and the answer say the same of the check. Where
 * the claims were checked fact by fact its line follows the last citation check; where they were not, it stands in
 * that row's place, as it says of the citations itself; with no citation check listed, it stands before the outcome.
 */
function withHeadline(all: Row[], headline: HeadlineView | null): Row[] {
  if (!headline) return all;
  const row: Row = { kind: "checked", key: "checked", headline };
  const last = all.map((r) => r.kind).lastIndexOf("verified");
  if (last >= 0) return [...all.slice(0, headline.mark === "none" ? last : last + 1), row, ...all.slice(last + 1)];
  const end = all.findIndex((r) => r.kind === "outcome");
  return end >= 0 ? [...all.slice(0, end), row, ...all.slice(end)] : [...all, row];
}

/** A hash as a row shows it: its first twelve characters, as a commit's short hash is shown. */
function shortHash(hash?: string | null): string {
  return hash ? hash.slice(0, 12) : "no file";
}

/** What a line of a unified diff is, for its colour: added, removed, a hunk's header, or as it was. */
export function diffLine(line: string): string {
  if (line.startsWith("+++") || line.startsWith("---")) return "diff-file";
  if (line.startsWith("@@")) return "diff-hunk";
  if (line.startsWith("+")) return "diff-added";
  if (line.startsWith("-")) return "diff-removed";
  return "diff-kept";
}

/**
 * A file the agent changed (S070): what it did, the change as a diff with the file's hashes before and
 * after, and Undo. The core decides whether the file can be put back; this row only shows its words.
 */
function ChangeRow({ change, onUndo, open }: { change: FileChangeView; onUndo?: (change: number) => Promise<UndoneView>; open?: boolean }) {
  const [undone, setUndone] = useState<UndoneView | null>(null);
  const [asking, setAsking] = useState(false);
  const did = change.before == null ? "Created" : change.after == null ? "Deleted" : "Changed";
  const lines = change.diff.replace(/\n$/, "").split("\n");
  const undo = () => {
    if (!onUndo) return;
    setAsking(true);
    onUndo(change.id)
      .then(setUndone)
      .catch((e: unknown) => setUndone({ restored: false, words: `Undo could not be asked for: ${String(e)}` }))
      .finally(() => setAsking(false));
  };
  return (
    <li className="step change">
      <span className="step-words">
        {did} {change.path}
      </span>
      {onUndo && !undone?.restored ? (
        <button type="button" className="link" disabled={asking} aria-label={`Undo the change to ${change.path}`} onClick={undo}>
          Undo
        </button>
      ) : null}
      {undone ? (
        <span role="status" className={undone.restored ? "change-undone" : "change-undone refused"}>
          {undone.words}
        </span>
      ) : null}
      <details className="step-details" open={open}>
        <summary aria-label={`What changed in ${change.path}`}>What changed</summary>
        <pre className="diff" aria-label={`Diff of ${change.path}`}>
          {lines.map((line, i) => (
            <span key={i} className={diffLine(line)}>
              {line}
              {"\n"}
            </span>
          ))}
        </pre>
        <span className="change-hashes">
          SHA-256 before: {shortHash(change.before)} · after: {shortHash(change.after)}
        </span>
      </details>
    </li>
  );
}

/**
 * The files a turn changed, under its answer (S353): each with what changed in it, unfolded, and Undo. A change
 * made with no question asked is seen here, and so is one the person allowed; the step list keeps its own rows.
 */
export function ChangedFiles({ frames, onUndo }: { frames: TurnFrame[]; onUndo?: (change: number) => Promise<UndoneView> }) {
  const changes = frames.flatMap((f) => (f.kind === "changed" ? [f.change] : []));
  if (changes.length === 0) return null;
  return (
    <section className="changed-files" aria-label="Files changed">
      <h4>{changes.length === 1 ? "File changed" : "Files changed"}</h4>
      <ul className="steps">
        {changes.map((c) => (
          <ChangeRow key={c.id} change={c} onUndo={onUndo} open />
        ))}
      </ul>
    </section>
  );
}

/**
 * What a model is streaming now (S430), in a box that keeps to its end unless the person has scrolled back: what it
 * thinks, then the sentences of its reply. Shown only while its step runs, and said to be unchecked: the answer
 * comes after, with its sources. Not announced as it changes, which would read every word aloud.
 */
function NowStreaming({ streamed }: { streamed: Streamed }) {
  const writing = streamed.text !== "";
  const words = writing ? streamed.text : streamed.thinking;
  const box = useRef<HTMLDivElement | null>(null);
  const follow = useRef(true);
  useEffect(() => {
    if (box.current && follow.current) box.current.scrollTop = box.current.scrollHeight;
  }, [words]);
  if (words.trim() === "") return null;
  const label = writing ? "Writing, not checked yet" : "Thinking";
  return (
    <div className="step-streamed">
      <span className="step-streamed-label">{label}</span>
      <div
        ref={box}
        className={writing ? "step-streamed-words" : "step-streamed-words thinking"}
        role="region"
        aria-label={label}
        tabIndex={0}
        onScroll={(e) => {
          const el = e.currentTarget;
          follow.current = el.scrollHeight - el.scrollTop - el.clientHeight < 24;
        }}
      >
        {words}
      </div>
    </div>
  );
}

/** A turn's step list, open while the turn runs and folded once it ends. */
export function StepList({ frames, onApprove, onDeny, onUndo, openAt, headline, onOpenCodexPage }: StepListProps) {
  const all = withHeadline(rows(frames), headline ?? null);
  // The asks the person has answered on their cards, until the run goes on.
  const [sent, setSent] = useState<Set<number>>(new Set());
  const opened = useRef<HTMLLIElement | null>(null);
  const at = openAt ?? null;
  const found = at !== null && all.some((r) => r.kind === "step" && r.step === at.step);
  useEffect(() => {
    if (at !== null) opened.current?.scrollIntoView?.({ block: "center" });
  }, [at?.step, at?.n]);
  const outcome = all.find((r) => r.kind === "outcome");
  const steps = all.filter((r) => r.kind === "step");
  const current = steps[steps.length - 1];
  // An ask on a card that still waits for the person (S351): the list says so, and the card is brought into
  // view once, when it arrives, so its buttons are never below the fold unseen.
  const asking = all.find((r) => r.kind === "approval" && r.class !== "C" && r.waiting && !sent.has(r.effect));
  const askingAt = asking?.kind === "approval" ? asking.effect : null;
  const card = useRef<HTMLLIElement | null>(null);
  useEffect(() => {
    if (askingAt !== null) card.current?.scrollIntoView?.({ block: "end" });
  }, [askingAt]);
  const summary = outcome
    ? `${steps.length === 1 ? "1 step" : `${steps.length} steps`} · ${ENDING[outcome.ending]}`
    : askingAt !== null
      ? "Waiting for you: answer below"
      : current
        ? `Working: ${current.words}`
        : "Starting";
  return (
    <details className="steps" open={!outcome || at !== null}>
      <summary aria-busy={!outcome}>{summary}</summary>
      {at !== null && !found ? (
        <p role="status" className="muted small">
          {`Step ${at.step} is not in this list: a turn's steps are listed as it runs, and not kept once the chat is reopened.`}
        </p>
      ) : null}
      <ol className="step-rows">
        {all.map((r) => {
          if (r.kind === "step") {
            const running = !outcome && r === current;
            const streamed = r.tokens === 1 ? "1 token streamed" : `${r.tokens} tokens streamed`;
            const details = [r.who, r.cached ? "" : r.tokens > 0 ? streamed : ""].filter((d) => d !== "");
            const here = at !== null && r.step === at.step;
            return (
              <li
                key={r.key}
                ref={here ? opened : undefined}
                aria-current={here ? "step" : undefined}
                className={[running ? "step current" : "step", here ? "opened" : ""].filter((c) => c !== "").join(" ")}
              >
                <span className="step-words">{r.words}</span>
                {r.cached ? <span className="step-cached">answered from the cache</span> : null}
                {r.moved ? <span className="step-moved">{r.moved}</span> : null}
                {(r.noted ?? []).map((n, i) => (
                  <span key={i} className="step-noted">
                    {n}
                  </span>
                ))}
                {running ? <span className="step-working">working…</span> : null}
                {running && !r.cached ? r.streamed.map((s) => <NowStreaming key={s.effect} streamed={s} />) : null}
                {details.length > 0 ? (
                  <details className="step-details">
                    <summary aria-label={`Details of ${r.words}`}>Details</summary>
                    <span>{details.join(" · ")}</span>
                  </details>
                ) : null}
              </li>
            );
          }
          if (r.kind === "divider")
            return (
              <li key={r.key} className="step-divider" role="separator" aria-label={r.words}>
                {r.words}
              </li>
            );
          if (r.kind === "tool") {
            const read = onOpenCodexPage && r.failed === undefined ? codexPageRead(r.name, r.summary) : null;
            return (
              <li key={r.key} className={r.failed === undefined ? "step tool" : "step tool failed"}>
                <span className="step-words">{r.failed === undefined ? toolWords(r.name, r.summary) : toolFailedWords(r.name, r.summary, r.failed)}</span>
                {read !== null ? (
                  <button type="button" className="link" aria-label={`Open the Wiki page ${read}`} onClick={() => onOpenCodexPage?.(read)}>
                    Open the page
                  </button>
                ) : null}
                <details className="step-details">
                  <summary aria-label={`Details of ${toolWords(r.name, r.summary)}`}>Details</summary>
                  <code>
                    {r.name} {r.summary}
                  </code>
                </details>
              </li>
            );
          }
          if (r.kind === "approval" && r.notAsked !== undefined)
            return (
              <li key={r.key} className="step approval answered">
                <p>{r.notAsked.replace(/\.$/, "")}.</p>
              </li>
            );
          // A class (c) call is asked in the shell's own dialog, which alone can allow it (S067): its row
          // has no buttons, so nothing in the window answers it.
          if (r.kind === "approval" && r.class === "C")
            return (
              <li key={r.key} className="step approval dialog">
                <p>Asked in a dialog: {r.words}</p>
              </li>
            );
          // A class (b) call is answered here, on its card (S190): "Allow once" is for this call alone.
          // Once answered, or once the run has gone on, the row keeps its words and loses its buttons.
          if (r.kind === "approval" && (!r.waiting || sent.has(r.effect)))
            return (
              <li key={r.key} className="step approval answered">
                <p>{r.waiting ? `Sent: ${r.words}` : `Asked: ${r.words}`}</p>
              </li>
            );
          if (r.kind === "approval")
            return (
              <li key={r.key} className="step approval waiting" ref={r.effect === askingAt ? card : undefined}>
                <p>Waiting for you: {r.words}</p>
                <button
                  type="button"
                  onClick={() => {
                    setSent((s) => new Set(s).add(r.effect));
                    onApprove?.(r.effect);
                  }}
                >
                  Allow once
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setSent((s) => new Set(s).add(r.effect));
                    onDeny?.(r.effect);
                  }}
                >
                  Don't allow
                </button>
              </li>
            );
          if (r.kind === "change") return <ChangeRow key={r.key} change={r.change} onUndo={onUndo} />;
          if (r.kind === "verified")
            return (
              <li key={r.key} className={r.verification.verified ? "step verified" : "step verified failed"}>
                {citedWords(r.verification)}
              </li>
            );
          if (r.kind === "checked")
            return (
              <li key={r.key} className={r.headline.mark === "cross" ? "step verified failed" : "step verified"}>
                {r.headline.words}
              </li>
            );
          return (
            <li key={r.key} className={r.ending === "delivered" ? "step outcome" : "step outcome failed"}>
              {outcomeWords(r.ending, r.words)}
            </li>
          );
        })}
      </ol>
    </details>
  );
}
