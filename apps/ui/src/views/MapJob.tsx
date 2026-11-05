import { useState } from "react";
import { Channel, commands, type JobFrame } from "../bindings";
import { notAnswering } from "./failures";
import { JobProgress } from "./JobProgress";

/** Maps the selected project's folder and draws its frames; Stop asks the core to cancel. View state only. */
export function MapJob({ project, onFinished }: { project: string; onFinished: () => void }) {
  const [frame, setFrame] = useState<JobFrame | null>(null);
  const [words, setWords] = useState<string | null>(null);
  const [job, setJob] = useState<number | null>(null);

  const start = () => {
    const channel = new Channel<JobFrame>();
    channel.onmessage = (f) => {
      if (f.kind === "started") {
        setWords(f.words);
        setJob(f.job);
      }
      setFrame(f);
      if (f.kind === "finished") onFinished();
    };
    commands
      .mapProject(project, channel)
      .then(setJob)
      .catch((e: unknown) => setFrame({ kind: "failed", failure: notAnswering("The folder could not be mapped", e) }));
  };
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
