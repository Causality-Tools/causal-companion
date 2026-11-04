// Types the window needs that `crates/ipc` does not carry yet, shaped as the DTOs asked for. When the
// bindings carry them, this file goes and the views import them from ../bindings instead.

/** One check behind an answer, such as files opened, sensitivity or internet access, and its result. */
export type CheckView = {
  name: string;
  passed: boolean;
  words: string;
};

/** What the run read for an answer. Targeted reading names every part it skipped. */
export type ReadingView = {
  /** One line in plain words, such as "Read in full: everything the question rests on." */
  words: string;
  inFull: string[];
  inParts: string[];
  searchedOnly: string[];
  notRead: string[];
};

/** Who answered: a model and its host, by role. */
export type AnswererView = {
  role: string;
  model: string;
  host: string;
};

/** What "How this answer was made" shows beyond the claims and the verdict. */
export type MadeView = {
  checks: CheckView[];
  reading: ReadingView;
  answeredBy: AnswererView[];
  /** The harness tree's hash. */
  harness: string;
};
