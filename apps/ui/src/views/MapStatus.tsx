import type { MapFrame } from "../bindings";
import "../map-status.css";

/** What a map is doing now: the frame of the map's own channel that says its step (S296). */
export type MapDoing = Extract<MapFrame, { kind: "doing" }>;
/** The Wiki as a map writes it: its plan, then each page as the map gets to it (S298). */
export type MapWikiFrame = Exclude<MapFrame, { kind: "doing" }>;

const some = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

/**
 * A running map in the status bar, drawn from the newest frame of the map's own channel (S296): the step in
 * plain words with how far it has got where the core counts it, the document being read now, the things and
 * links so far, Watch, which opens the build view on it (S297), and Stop. View state only: every word and
 * number is the core's.
 */
export function MapStatus({ doing, onCancel, onWatch }: { doing: MapDoing; onCancel: () => void; onWatch?: () => void }) {
  const { words, counted, reading, things, links } = doing;
  const step = counted ? `${words}: ${counted.done} of ${counted.total}` : words;
  const others = reading.length - 1;
  return (
    <section className="job map-status" aria-label="Job">
      <p className="map-step" title={step}>
        {step}
      </p>
      {counted ? <progress value={counted.done} max={counted.total} /> : <progress />}
      {reading.length > 0 ? (
        <p className="map-reading" title={reading.join(", ")}>
          {others > 0 ? `${reading[others]} and ${others} more` : reading[0]}
        </p>
      ) : null}
      {things > 0 || links > 0 ? (
        <p className="map-counts">
          {some(things, "thing", "things")}, {some(links, "link", "links")}
        </p>
      ) : null}
      {onWatch ? (
        <button type="button" onClick={onWatch}>
          Watch
        </button>
      ) : null}
      <button type="button" onClick={onCancel}>
        Stop
      </button>
    </section>
  );
}
