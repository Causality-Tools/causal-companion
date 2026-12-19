import { Fragment, useState } from "react";
import type { AnswerView, CitationView } from "../bindings";
import { citeName, citeNumber, firstNumbers } from "./citations";
import { verdictWords } from "./StepList";

/** Putting an answer into the Working Document (S166): the section under the cursor, and the putting in. */
export type InsertInto = {
  section: string | null;
  put: (answer: AnswerView, mode: "cursor" | "section") => Promise<string>;
};

export type AnswerProps = {
  /** What the region is called; "Answer" unless it is drawn beside another, as a pass's chosen output is (S101). */
  label?: string;
  answer: AnswerView;
  onOpenCitation: (citation: CitationView) => void;
  onAskAgainInFull: () => void;
  /** Present when a Working Document is open in the editor. */
  insert?: InsertInto;
  /** Writes the answer as a Word document into the project's outputs folder (S086); the words say where. */
  create?: (answer: AnswerView) => Promise<string | null>;
};

/** The kind the turn worked as, and whether it was source-checked (S181, S182). */
export function KindTag({ answer }: { answer: AnswerView }) {
  const kind = answer.kind;
  if (!kind) return null;
  return (
    <p className="kind-tag" aria-label="Kind of task">
      <span className="tag">{kind.words}</span>{" "}
      {answer.written ? (
        <span className="not-checked">{answer.written.label}</span>
      ) : kind.checked ? (
        <span className="muted small">Source-checked</span>
      ) : null}
    </p>
  );
}

/**
 * What an unchecked kind delivered (S182): a draft's, an edit's or a transformation's text, each gap the
 * core marked `[missing: …]` shown as missing, or a chat's reply; the files it changed; caveats. It says
 * "Not source-checked" and is never drawn with a verdict.
 */
function WrittenResult({ label, answer, create }: { label: string; answer: AnswerView; create?: (answer: AnswerView) => Promise<string | null> }) {
  const w = answer.written!;
  const [created, setCreated] = useState<string | null>(null);
  const write = () => {
    if (!create) return;
    setCreated(null);
    void create(answer)
      .then((said) => said && setCreated(said))
      .catch(() => setCreated("The document could not be written."));
  };
  const missing = /\[missing: ([^\]]*)\]/g;
  const words = (text: string) =>
    text.split(missing).map((part, i) =>
      i % 2 === 1 ? (
        <mark key={i} className="gap" title="Nothing the run read holds this">
          {`missing: ${part}`}
        </mark>
      ) : (
        part
      ),
    );
  // The title is said once (S264): a first heading that only repeats it is not shown under it.
  const showsTitle = w.title !== "" && w.sections.length > 1;
  const sameWords = (a: string, b: string) => showsTitle && a.trim().toLowerCase().replace(/\s+/g, " ") === b.trim().toLowerCase().replace(/\s+/g, " ");
  return (
    <section className="answer written" aria-label={label}>
      <KindTag answer={answer} />
      {w.done ? <p className="done">{w.done}</p> : null}
      {showsTitle ? <h4 className="written-title">{w.title}</h4> : null}
      {w.sections.map((s, i) => (
        <div key={i} className="written-section">
          {s.heading && !(i === 0 && sameWords(s.heading, w.title)) ? <h5>{s.heading}</h5> : null}
          {s.paragraphs.map((p, j) => (
            // Bold and italic as the writer gave them (S264); the words alone where nothing is formatted.
            <p key={j}>
              {s.runs?.[j]
                ? s.runs[j]!.map((r, k) => {
                    const text = words(r.text);
                    const strong = r.bold ? <strong>{text}</strong> : text;
                    return <Fragment key={k}>{r.italic ? <em>{strong}</em> : strong}</Fragment>;
                  })
                : words(p)}
            </p>
          ))}
        </div>
      ))}
      {w.changes.length > 0 ? (
        <ol className="review-changes" aria-label="Changes suggested">
          {w.changes.map((c, i) => (
            <li key={i}>
              <del>{c.find}</del> <ins>{c.replace}</ins>
              <span className="muted small"> {c.why}</span>
            </li>
          ))}
        </ol>
      ) : null}
      {w.files.length > 0 ? (
        <div className="files-changed">
          <p className="caveats-head">Files changed</p>
          <ul>
            {w.files.map((f) => (
              <li key={f}>{f}</li>
            ))}
          </ul>
        </div>
      ) : null}
      {answer.caveats.length > 0 ? (
        <div className="caveats">
          <p className="caveats-head">Caveats</p>
          <ul>
            {answer.caveats.map((c, i) => (
              <li key={i}>{c}</li>
            ))}
          </ul>
        </div>
      ) : null}
      {create && w.sections.length > 0 ? (
        <div className="create-document">
          <button type="button" onClick={write}>
            Create a Word document
          </button>
          {created ? (
            <p role="status" className="created-said">
              {created}
            </p>
          ) : null}
        </div>
      ) : null}
    </section>
  );
}

/**
 * What the result drew on (S186), under every result of every kind: each document the run was shown, opening
 * at the first of its passages over the Companion pane, and the Wiki pages. From the run's record, never the
 * model's words.
 */
export function DrewOn({ answer, onOpenCitation }: { answer: AnswerView; onOpenCitation: (citation: CitationView) => void }) {
  const d = answer.drewOn;
  if (!d) return null;
  return (
    <details className="drew-on">
      <summary>What it drew on: {d.words}</summary>
      {d.documents.length > 0 ? (
        <ul aria-label="Documents it drew on">
          {d.documents.map((doc, i) => (
            <li key={i}>
              <button type="button" className="link" onClick={() => onOpenCitation(doc.opens)}>
                {doc.opens.title ?? doc.opens.doc}
              </button>{" "}
              <span className="muted small">{doc.passages === 1 ? "1 passage" : `${doc.passages} passages`}</span>
            </li>
          ))}
        </ul>
      ) : null}
      {d.pages.length > 0 ? (
        <ul aria-label="Wiki pages it drew on">
          {d.pages.map((p) => (
            <li key={p}>{p}</li>
          ))}
        </ul>
      ) : null}
    </details>
  );
}

/** The delivery: each claim with its numbered sources, unbacked claims and unverified references marked,
 * caveats and the verdict. An unchecked kind's is drawn as what it wrote, saying it was not checked. */
export function Answer({ label = "Answer", answer, onOpenCitation, onAskAgainInFull, insert, create }: AnswerProps) {
  return (
    <>
      {answer.written ? (
        <WrittenResult label={label} answer={answer} create={create} />
      ) : (
        <CheckedAnswer label={label} answer={answer} onOpenCitation={onOpenCitation} onAskAgainInFull={onAskAgainInFull} insert={insert} create={create} />
      )}
      <DrewOn answer={answer} onOpenCitation={onOpenCitation} />
    </>
  );
}

function CheckedAnswer({ label = "Answer", answer, onOpenCitation, onAskAgainInFull, insert, create }: AnswerProps) {
  const first = firstNumbers(answer.claims);
  const { unsupported, verified } = answer.verification;
  // Each reference the core could not verify, in its words: tagged beside its claim and listed whole (S083).
  const unverified = answer.claims.flatMap((c) => c.unverifiedReferences ?? []);
  const [said, setSaid] = useState<string | null>(null);
  const [putting, setPutting] = useState(false);
  const [created, setCreated] = useState<string | null>(null);
  const write = () => {
    if (!create) return;
    setCreated(null);
    void create(answer)
      .then((w) => w && setCreated(w))
      .catch(() => setCreated("The document could not be written."));
  };
  const put = (mode: "cursor" | "section") => {
    if (!insert) return;
    setPutting(true);
    setSaid(null);
    void insert
      .put(answer, mode)
      .then(setSaid)
      .catch(() => setSaid("The answer could not be put in."))
      .finally(() => setPutting(false));
  };
  return (
    <section className="answer" aria-label={label}>
      <KindTag answer={answer} />
      <p className="claims">
        {answer.claims.map((claim, i) => (
          <span key={i} className={claim.supported ? (claim.open ? "claim open" : "claim") : "claim unbacked"}>
            {claim.text}
            {claim.citations.map((c, j) => (
              <button
                key={j}
                type="button"
                className={c.found ? "cite found" : "cite"}
                aria-label={`Source ${citeNumber(c, first[i] + j)}: ${citeName(c)}${c.found ? ", found by the support check" : ""}`}
                title={c.found ? "Found by the support check in a document this claim cites; the answer was not written from it." : undefined}
                onClick={() => onOpenCitation(c)}
              >
                [{citeNumber(c, first[i] + j)}]
              </button>
            ))}
            {claim.supported ? null : <span className="tag">not backed</span>}
            {claim.open ? (
              <span className="tag open" title={claim.open}>
                not confirmed
              </span>
            ) : null}
            {claim.unverifiedReferences?.map((words, k) => (
              <span key={`r${k}`} className="tag" title={words}>
                Reference not verified
              </span>
            ))}{" "}
          </span>
        ))}
      </p>
      {unsupported > 0 || answer.caveats.length > 0 ? (
        <div className={unsupported > 0 ? "caveats failed" : "caveats"} role={unsupported > 0 ? "alert" : undefined}>
          <p className="caveats-head">
            {unsupported === 0
              ? "Caveats"
              : unsupported === 1
                ? "1 statement isn't backed by what it read. Don't rely on it."
                : `${unsupported} statements aren't backed by what it read. Don't rely on them.`}
          </p>
          {answer.caveats.length > 0 ? (
            <ul>
              {answer.caveats.map((c, i) => (
                <li key={i}>{c}</li>
              ))}
            </ul>
          ) : null}
          {unsupported > 0 ? (
            <button type="button" onClick={onAskAgainInFull}>
              Ask again with that read in full
            </button>
          ) : null}
        </div>
      ) : null}
      {unverified.length > 0 ? (
        <div className="caveats references" aria-label="References not verified">
          <p className="caveats-head">
            {unverified.length === 1 ? "1 reference could not be verified." : `${unverified.length} references could not be verified.`}
          </p>
          <ul>
            {unverified.map((words, i) => (
              <li key={i}>{words}</li>
            ))}
          </ul>
        </div>
      ) : null}
      {answer.headline ? (
        // The core's line, counting the claims as the support check left them (S249): a tick only when
        // every claim is stated by its sources, and no mark where they were not checked fact by fact.
        <p className={answer.headline.mark === "tick" ? "verdict" : answer.headline.mark === "cross" ? "verdict failed" : "verdict unchecked"}>
          {answer.headline.mark === "none" ? null : <span aria-hidden="true">{answer.headline.mark === "tick" ? "✓ " : "✗ "}</span>}
          {answer.headline.words}
        </p>
      ) : (
        <p className={verified ? "verdict" : "verdict failed"}>
          <span aria-hidden="true">{verified ? "✓ " : "✗ "}</span>
          {verdictWords(answer.verification)}
        </p>
      )}
      {insert ? (
        <div className="put-in">
          <button type="button" onClick={() => put("cursor")} disabled={putting}>
            Insert at the cursor
          </button>
          {insert.section ? (
            <button type="button" onClick={() => put("section")} disabled={putting}>
              Replace {insert.section}
            </button>
          ) : null}
          {said ? (
            <p role="status" className="put-in-said">
              {said}
            </p>
          ) : null}
        </div>
      ) : null}
      {create ? (
        <div className="create-document">
          <button type="button" onClick={write}>
            Create a Word document
          </button>
          {created ? (
            <p role="status" className="created-said">
              {created}
            </p>
          ) : null}
        </div>
      ) : null}
    </section>
  );
}
