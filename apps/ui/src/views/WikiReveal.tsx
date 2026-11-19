import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { CodexBlock, CodexPageView } from "../bindings";
import { prefersReducedMotion } from "../tokens";
import "./wiki.stage.css";
import { readingOf, unCited } from "./wikiReading";

/**
 * Reading pace: words a second, whatever the page's length, and how much faster when another page waits. A long
 * page is revealed as far as this many words, half a minute of them; the rest then stands whole beneath, to be
 * read by scrolling. Once all is shown, a page the reveal carried down returns to its head.
 */
const WORDS_A_SECOND = 14;
export const REVEALED_MOST = 420;
const HURRIED = 4;
/** How near its foot the page's scroll must be for the reveal to keep it there. */
const AT_FOOT_PX = 32;
/** How long a page revealed whole stays at its newest words before it returns to its head. */
export const HEAD_AFTER_MS = 1500;

/** A block's text as the words to show one after another, each with the space before it, so nothing is lost. */
const wordsOf = (block: CodexBlock): string[] => (block.kind === "diagram" ? block.source : unCited(block.text)).match(/\s*\S+/g) ?? [];

const Words = ({ words, take }: { words: string[]; take: number }) =>
  words.slice(0, take).map((w, i) => (
    <span key={i} className="wiki-word">
      {w}
    </span>
  ));

/** One block as far as it has been shown. Memoised: a block shown whole is never drawn again as the next fills. */
const Part = memo(function Part({ block, words, take }: { block: CodexBlock; words: string[]; take: number }) {
  const said = <Words words={words} take={take} />;
  switch (block.kind) {
    case "heading":
      return block.level <= 1 ? <h3>{said}</h3> : block.level === 2 ? <h4>{said}</h4> : <h5>{said}</h5>;
    case "paragraph":
      return <p>{said}</p>;
    case "quote":
      return <blockquote>{said}</blockquote>;
    case "code":
      return (
        <pre>
          <code>{said}</code>
        </pre>
      );
    case "listItem":
      return <li>{said}</li>;
    case "diagram":
      return (
        <figure className="codex-diagram">
          <figcaption role="note">This {block.language} diagram could not be drawn here; its source:</figcaption>
          <pre>
            <code>{said}</code>
          </pre>
        </figure>
      );
  }
});

/**
 * A finished Wiki page revealed at reading pace (S299, ADR 0116): its own kept text, block by block and word by
 * word, each word with a short fade; never a model's words as they arrive, and never more than the page holds.
 * `whole` shows it all at once, as does reduced motion. `hurried` quickens it while another page waits its turn.
 * While it is revealed the page keeps its newest words in sight in its own scroll, unless the person has
 * scrolled away from them. `onRevealed` is told once the whole page is shown.
 */
export function WikiReveal({
  page,
  whole = false,
  hurried = false,
  onRevealed,
}: {
  page: CodexPageView;
  whole?: boolean;
  hurried?: boolean;
  onRevealed?: (path: string) => void;
}) {
  // Its prose, not its machinery: no title twice, no opening note, no evidence lists, no citation marks.
  const blocks = useMemo(() => readingOf(page, whole), [page.path, page.asOf, page.bodyMd, whole]);
  // The page as it was written: a second read of the same writing does not start it again.
  const words = useMemo(() => blocks.map(wordsOf), [blocks]);
  const total = useMemo(() => words.reduce((n, w) => n + w.length, 0), [words]);
  const atOnce = whole || prefersReducedMotion();
  const [shown, setShown] = useState(atOnce ? total : 0);
  const quick = useRef(hurried);
  quick.current = hurried;
  const told = useRef({ revealed: onRevealed });
  told.current = { revealed: onRevealed };
  const body = useRef<HTMLDivElement>(null);
  const atFoot = useRef(true);

  useEffect(() => {
    if (atOnce || total === 0) {
      setShown(total);
      told.current.revealed?.(page.path);
      return;
    }
    setShown(0);
    const most = Math.min(total, REVEALED_MOST);
    let count = 0;
    let last: number | null = null;
    let frame = requestAnimationFrame(function step(now: number) {
      count += last === null ? 1 : ((now - last) / 1000) * WORDS_A_SECOND * (quick.current ? HURRIED : 1);
      last = now;
      if (count >= most) {
        setShown(total);
        return told.current.revealed?.(page.path);
      }
      setShown(Math.floor(count));
      frame = requestAnimationFrame(step);
    });
    return () => cancelAnimationFrame(frame);
  }, [words, atOnce]);
  // The newest words stay in sight as they arrive; a page shown whole starts at its head.
  useLayoutEffect(() => {
    const box = body.current;
    // Not for what stands whole beneath a long page's revealed words: the page stays where the reveal left it.
    if (box && !atOnce && atFoot.current && shown <= REVEALED_MOST) box.scrollTop = box.scrollHeight;
  }, [shown]);
  const onScroll = () => {
    const box = body.current;
    if (box) atFoot.current = box.scrollHeight - box.scrollTop - box.clientHeight < AT_FOOT_PX;
  };
  // Revealed whole, a page the reveal carried down returns to its head after a moment, so it is read from the top
  // (S304); one the person has scrolled is left where they put it.
  const revealedAll = !atOnce && total > 0 && shown >= total;
  useEffect(() => {
    if (!revealedAll) return;
    const back = setTimeout(() => {
      const box = body.current;
      if (box && atFoot.current && box.scrollTop > 0 && typeof box.scrollTo === "function")
        box.scrollTo({ top: 0, behavior: prefersReducedMotion() ? "auto" : "smooth" });
    }, HEAD_AFTER_MS);
    return () => clearTimeout(back);
  }, [revealedAll, page.path]);

  // Each block as far as the words shown reach; a run of list items is one list.
  const parts: ReactNode[] = [];
  let left = Math.min(shown, total);
  let items: ReactNode[] = [];
  const closeList = () => {
    if (items.length > 0) parts.push(<ul key={`list-${parts.length}`}>{items}</ul>);
    items = [];
  };
  blocks.forEach((block, i) => {
    const take = Math.min(left, words[i].length);
    left -= take;
    if (take === 0) return;
    const part = <Part key={i} block={block} words={words[i]} take={take} />;
    if (block.kind === "listItem") return void items.push(part);
    closeList();
    parts.push(part);
  });
  closeList();

  return (
    <article className="wiki-reveal" aria-label={`Wiki page: ${page.title}`} aria-busy={shown < total}>
      <h3 className="wiki-reveal-title">{page.title}</h3>
      {page.description ? <p className="wiki-reveal-description">{unCited(page.description)}</p> : null}
      <div className="codex-body" ref={body} onScroll={onScroll}>
        {(page.blocks ?? []).length === 0 ? <pre className="codex-raw">{page.bodyMd}</pre> : parts}
      </div>
    </article>
  );
}
