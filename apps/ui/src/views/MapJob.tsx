import { useEffect, useRef, useState } from "react";
import { Channel, commands, type JobFrame } from "../bindings";
import { notAnswering } from "./failures";
import { JobProgress } from "./JobProgress";

/**
 * Maps the selected project's folder and draws its frames; Stop asks the core to cancel. View state only.
 * `startNow` starts the mapping as the view appears, for a project just made: a folder starts mapping at
 * once, so nobody asks a project with nothing read.
 */
export function MapJob({
  project,
  onFinished,
  onRunning,
  onProgress,
  startNow = false,
}: {
  project: string;
  onFinished: () => void;
  /** Told when a map starts and when it ends, however it ends. */
  onRunning?: (running: boolean) => void;
  /** Told at each step of its progress, so what it builds can be shown as it grows (S046). */
  onProgress?: () => void;
  startNow?: boolean;
}) {
  const [frame, setFrame] = useState<JobFrame | null>(null);
  const [words, setWords] = useState<string | null>(null);
  const [job, setJob] = useState<number | null>(null);
  // Once only, even when React runs the effect twice in development.
  const started = useRef(false);

  const start = () => {
    const channel = new Channel<JobFrame>();
    channel.onmessage = (f) => {
      if (f.kind === "started") {
        setWords(f.words);
        setJob(f.job);
      }
      setFrame(f);
      onRunning?.(f.kind === "started" || f.kind === "progress");
      if (f.kind === "progress") onProgress?.();
      if (f.kind === "finished") onFinished();
    };
    onRunning?.(true);
    commands
      .mapProject(project, channel)
      .then(setJob)
      .catch((e: unknown) => {
        onRunning?.(false);
        setFrame({ kind: "failed", failure: notAnswering("The folder could not be mapped", e) });
      });
  };
  useEffect(() => {
    if (startNow && !started.current) {
      started.current = true;
      start();
    }
    // Only as the view appears: a project's view is keyed by its id.
  }, []);
  const cancel = () => {
    if (job !== null) void commands.cancelJob(job);
  };

  return (
    <JobProgress
      words={words}
      frame={frame}
      onStart={start}
      onCancel={cancel}
      startWords="Map this folder"
      againWords="Map it again"
    />
  );
}
