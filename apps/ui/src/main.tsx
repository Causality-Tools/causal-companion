import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { SettingsWindow } from "./views/SettingsWindow";
import "./app.css";
import { listenForLooks } from "./look";

// The look line (S236): in a development run, a script can run a step here; a release build has none.
listenForLooks();

const root = document.getElementById("root");
if (root) {
  createRoot(root).render(
    <StrictMode>
      {window.location.hash === "#settings" ? <SettingsWindow /> : <App />}
    </StrictMode>,
  );
}
