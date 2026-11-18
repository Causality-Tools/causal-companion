import { useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { commands, type CodexTree, type Failure } from "../bindings";
import { notAnswering } from "./failures";
import { NO_WIKI_BUILD, wikiRows, type WikiBuild, type WikiFolderRows, type WikiTelling } from "./wikiBuild";

const nothingTold = () => NO_WIKI_BUILD;
const neverHeard = () => () => undefined;

/**
 * A project's Wiki as it stands and as a map is writing it (S299): the tree the core keeps, read as the view
 * opens, again each time the map is through with a page, and again when `refresh` changes; and over it what the
 * map has told, as rows to draw. A read that fails says so and leaves the tree as it was; the next read that
 * answers takes the failure away. Reads never overlap: one asked for while another is out waits for it.
 */
export function useLiveWiki(
  project: string,
  telling: WikiTelling | undefined,
  running: boolean,
  refresh = 0,
): { build: WikiBuild; tree: CodexTree | null; failure: Failure | null; folders: WikiFolderRows[] } {
  const build = useSyncExternalStore(telling?.subscribe ?? neverHeard, telling ? () => telling.get(project) : nothingTold);
  const [tree, setTree] = useState<CodexTree | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const reads = useRef({ live: true, out: false, again: false });

  const read = () => {
    const r = reads.current;
    if (r.out) {
      r.again = true;
      return;
    }
    r.out = true;
    const done = () => {
      r.out = false;
      if (r.again && r.live) {
        r.again = false;
        read();
      }
    };
    commands
      .codexTree(project)
      .then((got) => {
        if (r.live) {
          if (got.status === "ok") {
            setTree(got.data);
            setFailure(null);
          } else setFailure(got.error);
        }
        done();
      })
      .catch((e: unknown) => {
        if (r.live) setFailure(notAnswering("The Wiki could not be loaded", e));
        done();
      });
  };

  useEffect(() => {
    reads.current.live = true;
    return () => {
      reads.current.live = false;
    };
  }, []);
  // As the view opens, as a map ends (`refresh`), and each time the map is through with a page.
  const through = build.last && build.last.state !== "writing" ? build.last : null;
  useEffect(read, [project, refresh, through]);

  const folders = useMemo(() => wikiRows(tree, build, running), [tree, build, running]);
  return { build, tree, failure, folders };
}
