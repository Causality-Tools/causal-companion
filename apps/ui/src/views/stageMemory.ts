// Where the things of the graph last shown stood, and where the camera was (S295, S297): the build view and the
// centre each have a stage of their own, and one that opens after the other takes the picture up as it was left
// in place of laying the graph out afresh. Only the last graph shown is remembered, and nothing is kept beyond
// the window's own life.

export type Place = { x: number; y: number; z: number };
export type StageMemory = { places: ReadonlyMap<string, Place>; layout: string; camera: { at: Place; looks: Place } };

let kept: { key: string; memory: StageMemory } | null = null;

/** Keeps where each placed thing of `key`'s graph stands and where the camera is; a stage with nothing placed keeps nothing. */
export function rememberStage(key: string, nodes: readonly { id: string; x?: number; y?: number; z?: number }[], layout: string, at: Place, looks: Place) {
  const places = new Map<string, Place>();
  for (const n of nodes) if (n.x !== undefined) places.set(n.id, { x: n.x, y: n.y ?? 0, z: n.z ?? 0 });
  if (places.size === 0) return;
  kept = { key, memory: { places, layout, camera: { at: { x: at.x, y: at.y, z: at.z }, looks: { x: looks.x, y: looks.y, z: looks.z } } } };
}

/** What was kept of `key`'s graph, if it was the last one shown. */
export function rememberedStage(key: string): StageMemory | null {
  return kept !== null && kept.key === key ? kept.memory : null;
}

/** Forgets what was kept: a test starts from nothing. */
export function forgetStage() {
  kept = null;
}
