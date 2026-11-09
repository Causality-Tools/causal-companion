import { useEffect, useState } from "react";
import { Channel, commands, type Failure, type JobFrame, type ModelOfferView } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { JobProgress } from "./JobProgress";
import { notAnswering } from "./failures";

/**
 * Settings › On this computer (S018): each in-app model the app offers, with what it is for, its size and its
 * licence, and what the licence limits in plain words. Nothing downloads until the person says yes to that
 * model; the download then shows its progress and can be stopped. View state only.
 */
export function InAppModels() {
  const [offers, setOffers] = useState<ModelOfferView[]>([]);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [asking, setAsking] = useState<ModelOfferView | null>(null);
  const [frame, setFrame] = useState<JobFrame | null>(null);
  const [words, setWords] = useState<string | null>(null);
  const [job, setJob] = useState<number | null>(null);

  const read = () =>
    commands
      .modelsOffered()
      .then((r) => (r.status === "ok" ? setOffers(r.data) : setFailure(r.error)))
      .catch((e: unknown) => setFailure(notAnswering("The models on offer could not be read", e)));
  useEffect(() => {
    void read();
  }, []);

  const download = (m: ModelOfferView) => {
    setAsking(null);
    const channel = new Channel<JobFrame>();
    channel.onmessage = (f) => {
      if (f.kind === "started") {
        setWords(f.words);
        setJob(f.job);
      }
      setFrame(f);
      if (f.kind === "finished") void read();
    };
    commands
      .downloadModel(m.id, channel)
      .then(setJob)
      .catch((e: unknown) => setFrame({ kind: "failed", failure: notAnswering("The model could not be downloaded", e) }));
  };

  return (
    <section className="settings-section in-app-models" aria-label="On this computer">
      <h3>On this computer</h3>
      <p className="muted">Models that run inside the app, with no server. Each downloads only when you say so.</p>
      {failure ? <FailureNotice failure={failure} /> : null}
      <ul className="model-offers">
        {offers.map((m) => (
          <li key={m.id} aria-label={m.name}>
            <strong>{m.name}</strong> · {m.size}
            <p>{m.purpose}</p>
            <p className="muted">Licence: {m.licence}</p>
            {m.licenceLimits ? <p className="licence-limits">Its licence limits use: {m.licenceLimits}</p> : null}
            {m.here ? (
              <p className="muted">On this computer.</p>
            ) : (
              <button type="button" onClick={() => setAsking(m)} disabled={frame?.kind === "started" || frame?.kind === "progress"}>
                Download…
              </button>
            )}
          </li>
        ))}
      </ul>
      {asking ? (
        <div className="sharing-change" role="alertdialog" aria-label={`Download ${asking.name}`}>
          <p>
            Download {asking.name}, {asking.size}? It comes through the app's own connection and is checked against its
            published hash before it is used. Licence: {asking.licence}.
            {asking.licenceLimits ? ` Its licence limits use: ${asking.licenceLimits}` : ""}
          </p>
          <div className="form-buttons">
            <button type="button" onClick={() => download(asking)}>
              Download
            </button>
            <button type="button" onClick={() => setAsking(null)}>
              Cancel
            </button>
          </div>
        </div>
      ) : null}
      {frame ? (
        <JobProgress
          words={words}
          frame={frame}
          onStart={() => undefined}
          onCancel={() => {
            if (job !== null) void commands.cancelJob(job);
          }}
          againWords="Download again"
        />
      ) : null}
    </section>
  );
}
