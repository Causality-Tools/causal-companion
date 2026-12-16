import { useCallback, useEffect, useRef, useState } from "react";
import { commands, type Failure } from "../bindings";
import { notAnswering } from "./failures";
import { applyGrowth, evidenceAround, mergeSlice, newFeed, viewOf, type Feed, type FeedView } from "./graphFeed";

/** How often the feed is read while a map runs: the core answers each read on one thread, so no faster. */
export const FEED_BEAT = 400;
/** How long before a read that failed with no map running is tried again, and how many times. */
const FEED_RETRY = 2000;
const FEED_TRIES = 3;
/** How many of the best connected things the stored graph is read for, for evidence and dates: the core's most. */
const STORED = 500;
/** How many things round a chosen one its evidence is read with. */
const AROUND = 200;

/**
 * A project's graph as the core's feed builds it (S295, ADR 0115). As the view opens the feed is read from
 * nothing, which replays the graph in the order it was stored; while a map runs it is read again on a short
 * beat, and once more as the map ends. Each read is applied as given to what is held, so what is drawn is never
 * built again: `view` is a fresh list of the same things and links. When no map runs the stored graph is read
 * once for what the feed leaves out, evidence and dates. A read that fails is shown, leaves what is drawn as it
 * was, and is tried again. `choose` reads a chosen thing's or link's evidence when the feed brought none.
 */
export function useGraphFeed(project: string, mapping: boolean): { view: FeedView | null; failure: Failure | null; choose: (id: string) => void; refresh: () => void } {
  const [view, setView] = useState<FeedView | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const feed = useRef<Feed>(newFeed());
  const running = useRef(mapping);
  running.current = mapping;
  const wake = useRef<(() => void) | null>(null);

  useEffect(() => {
    let live = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let busy = false;
    let again = false;
    let fails = 0;
    let shown = false;
    const held = newFeed();
    feed.current = held;
    setView(null);
    setFailure(null);

    const read = async (): Promise<boolean> => {
      let changed = false;
      for (;;) {
        const r = await commands.graphGrowth(project, held.since);
        if (r.status !== "ok") throw r.error;
        if (!live) return changed;
        changed = applyGrowth(held, r.data) || changed;
        if (!r.data.more) return changed;
      }
    };
    const settle = async (): Promise<boolean> => {
      const r = await commands.graphSlice(project, null, STORED);
      if (r.status !== "ok") throw r.error;
      if (!live) return false;
      const merged = mergeSlice(held, r.data);
      held.unsettled = false;
      return merged;
    };
    const turn = async () => {
      if (busy) {
        again = true;
        return;
      }
      busy = true;
      clearTimeout(timer);
      const mapped = running.current;
      let wait: number | null = mapped ? FEED_BEAT : null;
      let changed = false;
      try {
        changed = await read();
        if (live && !mapped && held.unsettled && held.nodes.size > 0) changed = (await settle()) || changed;
        if (live) {
          fails = 0;
          setFailure(null);
        }
      } catch (e) {
        if (live) {
          fails += 1;
          setFailure(isFailure(e) ? e : notAnswering("The graph could not be read", e));
          wait = mapped ? FEED_BEAT : fails < FEED_TRIES ? FEED_RETRY : null;
        }
      }
      busy = false;
      if (!live) return;
      // What was read is drawn even when a later read of the same turn failed; nothing read, nothing changes.
      if (changed || (!shown && fails === 0)) {
        shown = true;
        setView(viewOf(held));
      }
      if (again || running.current !== mapped) {
        again = false;
        void turn();
      } else if (wait !== null) timer = setTimeout(() => void turn(), wait);
    };
    wake.current = () => void turn();
    void turn();
    return () => {
      live = false;
      wake.current = null;
      clearTimeout(timer);
    };
  }, [project]);

  // A map starting sets the beat going; a map ending has the feed read once more, and the stored graph settled on.
  const first = useRef(true);
  useEffect(() => {
    if (first.current) {
      first.current = false;
      return;
    }
    wake.current?.();
  }, [mapping]);

  const choose = useCallback(
    (id: string) => {
      const held = feed.current;
      const around = evidenceAround(held, id);
      if (around === null) return;
      commands
        .graphSlice(project, around, AROUND)
        .then((r) => {
          if (feed.current !== held) return;
          if (r.status !== "ok") return setFailure(r.error);
          if (mergeSlice(held, r.data)) setView(viewOf(held));
        })
        .catch((e: unknown) => feed.current === held && setFailure(notAnswering("The evidence could not be read", e)));
    },
    [project],
  );

  // What the person changed in the map is read as soon as they change it (S428).
  const refresh = useCallback(() => wake.current?.(), []);

  return { view, failure, choose, refresh };
}

function isFailure(e: unknown): e is Failure {
  return typeof e === "object" && e !== null && "problem" in e && "message" in e;
}
