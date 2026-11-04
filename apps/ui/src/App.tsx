import { useEffect, useState } from "react";
import { commands, type AppInfo } from "./bindings";

// The window draws what the core hands it and holds view state only (ADR 0044).
export function App() {
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [failure, setFailure] = useState<string | null>(null);

  useEffect(() => {
    commands
      .appInfo()
      .then(setInfo)
      .catch((e: unknown) => setFailure(String(e)));
  }, []);

  return (
    <div className="window">
      <nav className="rail" aria-label="Projects and chats">
        <h1 className="brand">Causal Companion</h1>
        <p className="empty">No projects yet</p>
        <footer className="rail-foot">{info ? `Version ${info.version}` : null}</footer>
      </nav>
      <main className="thread" aria-label="Chat">
        <p className="empty">Choose a folder to start a project.</p>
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
