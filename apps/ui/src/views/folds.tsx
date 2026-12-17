import { useState } from "react";

// How the person left each tree's folders, for as long as the window is open: a pane folded away, or another
// project looked at, finds them as they were.
const left = new Map<string, ReadonlyMap<string, boolean>>();

/** Which folders of a tree are open (S439). A folder neither opened nor closed yet stands as the tree has it. */
export function useFolds(tree: string) {
  const [folds, setFolds] = useState<ReadonlyMap<string, boolean>>(() => left.get(tree) ?? new Map());
  const set = (folders: readonly string[], open: boolean) =>
    setFolds((was) => {
      if (folders.every((f) => was.get(f) === open)) return was;
      const now = new Map(was);
      for (const f of folders) now.set(f, open);
      left.set(tree, now);
      return now;
    });
  return { isOpen: (folder: string, otherwise = false) => folds.get(folder) ?? otherwise, set };
}

/** The folders a path sits in, outermost first: "a" and "a/b" for "a/b/c.md". */
export function foldersOf(path: string): string[] {
  const parts = path.split("/").slice(0, -1);
  return parts.map((_, i) => parts.slice(0, i + 1).join("/"));
}

/**
 * A folder's row, or the mark beside a page that has pages under it: a click opens or closes it, and so do the
 * right and left arrows. With no words of its own it is the mark alone, and `label` names it for a reader.
 */
export function Fold({ open, onFold, className = "", label, title, children }: { open: boolean; onFold: (open: boolean) => void; className?: string; label?: string; title?: string; children?: React.ReactNode }) {
  return (
    <button
      type="button"
      className={`fold ${className}`.trim()}
      aria-expanded={open}
      aria-label={label}
      title={title}
      onClick={() => onFold(!open)}
      onKeyDown={(e) => {
        if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
        e.preventDefault();
        onFold(e.key === "ArrowRight");
      }}
    >
      {children}
    </button>
  );
}
