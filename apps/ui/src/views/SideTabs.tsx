export type SideTab = "graph" | "codex" | "project" | "jobs" | "hosts";

export type SideTabsProps = {
  tab: SideTab;
  onTab: (tab: SideTab) => void;
};

const TABS: [SideTab, string][] = [
  ["graph", "Graph"],
  ["codex", "Codex"],
  ["project", "Project"],
  ["jobs", "Jobs"],
  ["hosts", "Model hosts"],
];

/** The side panel's tabs: the graph, the Codex, the project's settings, long jobs and the model hosts. */
export function SideTabs({ tab, onTab }: SideTabsProps) {
  return (
    <div className="side-tabs" role="tablist" aria-label="Side panel views">
      {TABS.map(([id, words]) => (
        <button key={id} type="button" role="tab" aria-selected={tab === id} onClick={() => onTab(id)}>
          {words}
        </button>
      ))}
    </div>
  );
}
