import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { SettingsWindow } from "./views/SettingsWindow";
import "./app.css";

const root = document.getElementById("root");
if (root) {
  createRoot(root).render(
    <StrictMode>
      {window.location.hash === "#settings" ? <SettingsWindow /> : <App />}
    </StrictMode>,
  );
}
