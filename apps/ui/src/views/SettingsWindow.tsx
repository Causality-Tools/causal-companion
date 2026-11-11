import { useEffect, useState } from "react";
import { commands, events } from "../bindings";
import { AddonSources } from "./AddonSources";
import { EditorSettings } from "./EditorSettings";
import { HarnessSettings } from "./HarnessSettings";
import { Hosts } from "./Hosts";
import { About } from "./About";
import { AddOns } from "./AddOns";
import { CodexFolderSettings } from "./CodexFolder";
import { InAppModels } from "./InAppModels";
import { Sandbox } from "./Sandbox";
import { ScheduledTasks } from "./ScheduledTasks";
import { SearchEngines } from "./SearchEngines";
import { Security } from "./Security";

/**
 * Settings, in a window of its own (⌘,, S167, ADR 0084): the theme, the editor's settings, the model hosts
 * with the saved model replies, the search engines (S079), the Codex's folder (S058), the models on this
 * computer (S018), what protects the data's key (S106), the harness's settings (S105), the scheduled tasks
 * (S114), the add-ons the app carries (S116), whether the sandbox holds (S063) and the add-ons installed from
 * a pinned source after everything they hold is shown (S074). The theme is kept by the core, and every window
 * follows it.
 */
export function SettingsWindow() {
  const [dark, setDark] = useState(false);
  useEffect(() => {
    commands
      .theme()
      .then((r) => r.status === "ok" && setDark(r.data))
      .catch(() => undefined);
    let gone = false;
    const stop = events.themeChanged.listen((e) => !gone && setDark(e.payload.dark));
    return () => {
      gone = true;
      void stop.then((unlisten) => unlisten()).catch(() => undefined);
    };
  }, []);
  const choose = (next: boolean) => {
    setDark(next);
    void commands.setTheme(next).catch(() => undefined);
  };
  return (
    <div className="window settings-window" data-theme={dark ? "dark" : "light"}>
      <main className="settings-main" aria-label="Settings">
        <h1>Settings</h1>
        <section className="settings-section" aria-label="Appearance">
          <h3>Appearance</h3>
          <div className="form-buttons">
            <button type="button" className="toggle" aria-pressed={!dark} onClick={() => choose(false)}>
              Light
            </button>
            <button type="button" className="toggle" aria-pressed={dark} onClick={() => choose(true)}>
              Dark
            </button>
          </div>
        </section>
        <EditorSettings />
        <Hosts seen />
        <SearchEngines />
        <CodexFolderSettings />
        <InAppModels />
        <Security />
        <HarnessSettings />
        <ScheduledTasks />
        <AddOns />
        <Sandbox />
        <AddonSources />
        <About />
      </main>
    </div>
  );
}
