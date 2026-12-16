import { useEffect, useState } from "react";
import { commands, events } from "../bindings";
import { AddonSources } from "./AddonSources";
import { EditorSettings } from "./EditorSettings";
import { ExtractionBudget } from "./ExtractionBudget";
import { HarnessSettings } from "./HarnessSettings";
import { Help } from "./Help";
import { Hosts } from "./Hosts";
import { usePageShown } from "./pageShown";
import { About } from "./About";
import { AddOns } from "./AddOns";
import { InAppModels } from "./InAppModels";
import { Organisation } from "./Organisation";
import { Sandbox } from "./Sandbox";
import { SavedReplies } from "./SavedReplies";
import { ScheduledTasks } from "./ScheduledTasks";
import { SearchEngines } from "./SearchEngines";
import { Security } from "./Security";
import { Tailnet } from "./Tailnet";

/** The groups the app's settings fall into, each a tab of the Settings page. */
export type SettingsGroup = "general" | "models" | "network" | "harness" | "add-ons" | "security" | "help" | "about";

/** The theme, kept by the core: every window follows it. */
function Appearance({ onTheme }: { onTheme?: (dark: boolean) => void }) {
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
    onTheme?.(next);
    void commands.setTheme(next).catch(() => undefined);
  };
  return (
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
  );
}

/** The app's own tailnet connection, read only while its group is seen and the window is on screen. */
function TailnetSection({ seen }: { seen: boolean }) {
  const shown = usePageShown();
  return <Tailnet looking={seen && shown} />;
}

/**
 * The app's settings (S167), in groups: General holds the theme, the organisation's folder every project draws
 * on (S288), the editor's settings and the Wiki's folder (S058); Models the model hosts, the models on this computer (S018) and the saved model replies; Network the
 * app's own tailnet connection (S130) and the search engines (S079); Harness the harness's settings (S105), the
 * extraction budget every project follows (S287) and the scheduled tasks (S114); Add-ons the add-ons the app carries (S116) and those installed from a pinned
 * source after everything they hold is shown (S074); Security what protects the data's key (S106) and whether
 * the sandbox holds (S063); Help how to start and what to do when something fails (S429); About the app, its licences and its updates. `group` names the one to draw, and
 * without it every group is drawn, one after the other. `seen` is false while the group is covered.
 */
export function SettingsSections({ onTheme, group, seen = true }: { onTheme?: (dark: boolean) => void; group?: SettingsGroup; seen?: boolean } = {}) {
  const has = (g: SettingsGroup) => group === undefined || group === g;
  return (
    <>
      {has("general") ? (
        <>
          <Appearance onTheme={onTheme} />
          <Organisation />
          <EditorSettings />
        </>
      ) : null}
      {has("models") ? (
        <>
          <Hosts seen={seen} />
          <InAppModels />
          <SavedReplies />
        </>
      ) : null}
      {has("network") ? (
        <>
          <TailnetSection seen={seen} />
          <SearchEngines />
        </>
      ) : null}
      {has("harness") ? (
        <>
          <HarnessSettings />
          <ExtractionBudget />
          <ScheduledTasks />
        </>
      ) : null}
      {has("add-ons") ? (
        <>
          <AddOns />
          <AddonSources />
        </>
      ) : null}
      {has("security") ? (
        <>
          <Security />
          <Sandbox />
        </>
      ) : null}
      {has("help") ? <Help /> : null}
      {has("about") ? <About /> : null}
    </>
  );
}

/**
 * Settings in a window of its own (ADR 0084), as it was before Settings became a page of the main window (S277).
 * Parked: the window no longer opens it, and the shell's command stays.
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
  return (
    <div className="window settings-window" data-theme={dark ? "dark" : "light"}>
      <main className="settings-main" aria-label="Settings">
        <h1>Settings</h1>
        <SettingsSections onTheme={setDark} />
      </main>
    </div>
  );
}
