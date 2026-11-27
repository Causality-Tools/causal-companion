import { useEffect, useState, type FormEvent } from "react";
import { commands, type Failure, type TailnetView } from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

/** How often the connection's state is read while the tab is seen, and while a sign-in is waited for. */
const STATE_EVERY_MS = 10_000;
const SIGNING_IN_EVERY_MS = 3_000;

/** The clear margin a QR code needs around it to be read, in modules. */
const QUIET = 4;

/** The sign-in link as the QR code the core drew: its dark modules on white, whatever the theme. */
function LinkCode({ rows }: { rows: string[] }) {
  const side = rows.length + 2 * QUIET;
  const dark = rows
    .flatMap((row, y) => [...row].map((module, x) => (module === "#" ? `M${x + QUIET} ${y + QUIET}h1v1h-1z` : "")))
    .join("");
  return (
    <svg className="tailnet-code" role="img" aria-label="The sign-in link as a QR code" viewBox={`0 0 ${side} ${side}`} shapeRendering="crispEdges">
      <rect width={side} height={side} fill="#fff" />
      <path d={dark} fill="#000" />
    </svg>
  );
}

/** The app's own connection to a tailnet (S130), in Settings under Network: its state in the core's words, Join
 * with the link and QR code to sign in on another device, an auth key pasted instead, and Leave, which asks
 * first whenever the app has joined, since it deletes the connection's keys: also while a joined connection
 * waits to be signed in again. Cancel gives up only a first sign-in, which has kept nothing. Nothing shows in
 * a build that cannot join. The key goes to the core and is never shown again. View state only. */
export function Tailnet({ looking }: { looking: boolean }) {
  const [view, setView] = useState<TailnetView | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [busy, setBusy] = useState(false);
  const [keyOpen, setKeyOpen] = useState(false);
  const [key, setKey] = useState("");
  const [leaving, setLeaving] = useState(false);

  const signingIn = view?.state === "signing-in";
  // Read when the tab is seen and again while it stays seen, each read after the last one answers: every
  // 10 s, and every 3 s while the person signs in on another device, so it turns to On soon after.
  useEffect(() => {
    if (!looking) return;
    let stopped = false;
    let next: ReturnType<typeof setTimeout> | undefined;
    const read = () => {
      void commands
        .tailnetStatus()
        .then((r) => {
          if (!stopped && r.status === "ok") setView((before) => ({ ...r.data, said: before?.said }));
        })
        .catch(() => undefined)
        .then(() => {
          if (!stopped) next = setTimeout(read, signingIn ? SIGNING_IN_EVERY_MS : STATE_EVERY_MS);
        });
    };
    read();
    return () => {
      stopped = true;
      clearTimeout(next);
    };
  }, [looking, signingIn]);

  const act = (what: Promise<{ status: "ok"; data: TailnetView } | { status: "error"; error: Failure }>, words: string) => {
    setBusy(true);
    setFailure(null);
    what
      .then((r) => {
        if (r.status === "error") return setFailure(r.error);
        setView(r.data);
        setKey("");
        setKeyOpen(false);
      })
      .catch((e: unknown) => setFailure(notAnswering(words, e)))
      .finally(() => setBusy(false));
  };
  const join = () => act(commands.joinTailnet(null), "The tailnet could not be joined");
  const joinWithKey = (e: FormEvent) => {
    e.preventDefault();
    act(commands.joinTailnet(key), "The tailnet could not be joined");
  };
  const leave = () => {
    setLeaving(false);
    act(commands.leaveTailnet(), "The tailnet could not be left");
  };

  // Until the core says, the section says it is being read, never nothing (S322).
  if (view === null)
    return (
      <div className="settings-section tailnet" role="group" aria-label="Tailscale in the app">
        <h3>Tailscale in the app</h3>
        <p className="muted">Reading…</p>
      </div>
    );
  if (!view.available) return null;
  const on = view.state === "on";
  const started = on || signingIn || view.joined;
  // A first sign-in has kept nothing, so giving it up asks nothing; anything joined has keys to delete.
  const firstSignIn = signingIn && !view.joined;
  return (
    <div className="settings-section tailnet" role="group" aria-label="Tailscale in the app">
      <h3>Tailscale in the app</h3>
      <p className={view.state === "unreachable" ? "tailnet-state failed" : "tailnet-state"}>{view.words}</p>
      {view.said ? <p className="muted">{view.said}</p> : null}
      {signingIn && view.link ? (
        <div className="tailnet-sign-in">
          {view.code ? <LinkCode rows={view.code} /> : null}
          <span className="tailnet-link">{view.link}</span>
        </div>
      ) : null}
      <div className="form-buttons">
        {!started ? (
          <button type="button" disabled={busy} onClick={join}>
            {busy && !keyOpen ? "Joining…" : "Join my tailnet"}
          </button>
        ) : null}
        {!on && !view.joined && !keyOpen ? (
          <button type="button" disabled={busy} onClick={() => setKeyOpen(true)}>
            Use an auth key instead…
          </button>
        ) : null}
        {started && !leaving ? (
          <button type="button" disabled={busy} onClick={() => (firstSignIn ? leave() : setLeaving(true))}>
            {firstSignIn ? "Cancel" : "Leave"}
          </button>
        ) : null}
      </div>
      {keyOpen ? (
        <form aria-label="Join with an auth key" onSubmit={joinWithKey}>
          <label>
            Auth key <span className="muted">(used once to join, and never kept)</span>
            <input type="password" autoComplete="off" value={key} onChange={(e) => setKey(e.target.value)} required />
          </label>
          <button type="submit" disabled={busy}>
            {busy ? "Joining…" : "Join with this key"}
          </button>
          <button
            type="button"
            onClick={() => {
              setKey("");
              setKeyOpen(false);
            }}
          >
            Cancel
          </button>
        </form>
      ) : null}
      {leaving ? (
        <span className="host-stop-ask" role="group" aria-label="Leave the tailnet?">
          Leave the tailnet? The app's own connection stops and its keys are deleted; hosts reached only through it stop answering.{" "}
          <button type="button" onClick={leave}>
            Yes, leave
          </button>
          <button type="button" onClick={() => setLeaving(false)}>
            Cancel
          </button>
        </span>
      ) : null}
      {failure ? <FailureNotice failure={failure} /> : null}
    </div>
  );
}
