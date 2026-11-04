import { useEffect, useState } from "react";
import { commands, type AppInfo } from "./bindings";
import { ProjectRail } from "./views/ProjectRail";
import { Thread } from "./views/Thread";

// The window draws what the core hands it and holds view state only (ADR 0044).
// Projects and turns arrive with the Phase 2 commands; until then the rail and the thread are empty.
export function App() {
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [dark, setDark] = useState(false);
  const [selected, setSelected] = useState<string | null>(null);

  useEffect(() => {
    commands
      .appInfo()
      .then(setInfo)
      .catch((e: unknown) => setFailure(String(e)));
  }, []);

  const ignore = () => undefined;
  return (
    <div className="window" data-theme={dark ? "dark" : "light"}>
      <nav className="rail" aria-label="Projects and chats">
        <h1 className="brand">Causal Companion</h1>
        <ProjectRail projects={[]} selectedId={selected} onSelect={setSelected} />
        <footer className="rail-foot">
          <button type="button" className="theme-toggle" aria-pressed={dark} onClick={() => setDark(!dark)}>
            Dark theme
          </button>
          <span>{info ? `Version ${info.version}` : null}</span>
        </footer>
      </nav>
      <main className="thread" aria-label="Chat">
        <Thread turns={[]} onOpenCitation={ignore} onAskAgainInFull={ignore} onApprove={ignore} onDeny={ignore} />
        {failure ? (
          <p role="alert" className="failure">
            The app could not describe itself: {failure}
          </p>
        ) : null}
      </main>
      <aside className="side" aria-label="Side panel" />
    </div>
  );
}
