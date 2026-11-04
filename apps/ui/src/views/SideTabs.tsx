export type SideTab = "graph" | "codex" | "jobs";

export type SideTabsProps = {
  tab: SideTab;
  onTab: (tab: SideTab) => void;
};

const TABS: [SideTab, string][] = [
  ["graph", "Graph"],
  ["codex", "Codex"],
  ["jobs", "Jobs"],
];

/** The side panel's tabs: the graph, the Codex and long jobs. */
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
