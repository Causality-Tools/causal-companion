import { useEffect, useRef, useState } from "react";
import { Channel, commands, type JobFrame } from "../bindings";
import { notAnswering } from "./failures";
import { JobProgress } from "./JobProgress";

/**
 * Embeds a project's passages again when its search by meaning is behind (S019): after the meaning model
 * changes, or while new passages wait. It starts on its own as the project opens, says what search cannot
 * reach until it finishes, and can be stopped. Nothing shows when search by meaning reaches every passage.
 * View state only.
 */
export function EmbedJob({ project }: { project: string }) {
  const [behind, setBehind] = useState<string | null>(null);
  const [frame, setFrame] = useState<JobFrame | null>(null);
  const [words, setWords] = useState<string | null>(null);
  const [job, setJob] = useState<number | null>(null);
  // Once only, even when React runs the effect twice in development.
  const asked = useRef(false);

  const start = () => {
    const channel = new Channel<JobFrame>();
    channel.onmessage = (f) => {
      if (f.kind === "started") {
        setWords(f.words);
        setJob(f.job);
      }
      setFrame(f);
      if (f.kind === "finished") setBehind(null);
    };
    commands
      .embedProject(project, channel)
      .then(setJob)
      .catch((e: unknown) => setFrame({ kind: "failed", failure: notAnswering("The passages could not be embedded", e) }));
  };

  useEffect(() => {
    if (asked.current) return;
    asked.current = true;
    commands
      .meaningBehind(project)
      .then((r) => {
        if (r.status === "ok" && r.data) {
          setBehind(r.data);
          start();
        }
      })
      .catch(() => undefined);
    // Only as the view appears: it is keyed by the project's id.
  }, []);

  if (frame === null && behind === null) return null;
  return (
    <div className="embed-job">
      {behind && frame?.kind !== "finished" ? <p className="muted">{behind}</p> : null}
      <JobProgress
        words={words}
        frame={frame}
        onStart={start}
        onCancel={() => {
          if (job !== null) void commands.cancelJob(job);
        }}
        startWords="Embed the passages"
        againWords="Embed the rest"
      />
    </div>
  );
}
