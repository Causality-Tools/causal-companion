import { useState } from "react";
import { Channel, commands, type JobFrame } from "../bindings";
import { JobProgress } from "./JobProgress";

// Runs the core's test job and draws its frames; Stop asks the core to cancel it. View state only.
export function CountJob() {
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
    };
    commands
      .startCount(30, channel)
      .then(setJob)
      .catch((e: unknown) =>
        setFrame({
          kind: "failed",
          failure: {
            problem: "window/job-not-started",
            message: `The job could not start: ${String(e)}`,
            nextStep: "Try again; if it keeps happening, restart the app.",
          },
        }),
      );
  };
  const cancel = () => {
    if (job !== null) void commands.cancelJob(job);
  };

  return <JobProgress words={words} frame={frame} onStart={start} onCancel={cancel} />;
}
