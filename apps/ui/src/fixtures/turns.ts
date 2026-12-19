// Test-only data, shaped by the bindings' types. Invented content; never imported by a production path.
import type { AnswerView, MadeView, ProjectSummary, TurnFrame } from "../bindings";

export const projects: ProjectSummary[] = [
  { id: "p1", name: "Exhibition review", folder: "/Users/someone/Documents/exhibition", documents: 13, mapped: true, private: false },
  { id: "p2", name: "Reading notes", folder: null, documents: 1, mapped: false, private: false },
];

export const question = "What led to the delay, and who decided it?";

/** A turn streaming mid-way: a plan step with a tool call, then a reading step whose tokens are still arriving. */
export const midwayFrames: TurnFrame[] = [
  { kind: "stepStarted", step: 1, words: "Finding what the question names", role: "planner" },
  { kind: "toolCall", effect: 1, name: "resolve", summary: "found the Director and the postponed opening" },
  { kind: "stepStarted", step: 2, words: "Reading 4 documents in full", role: "part reader", model: "qwen3.8:27b", host: "studio.local:11434" },
  { kind: "token", effect: 2, text: "The board minutes of 14 March", tokens: 1 },
  { kind: "token", effect: 2, text: " record the vote to postpone", tokens: 1 },
];

export const doneFrames: TurnFrame[] = [
  ...midwayFrames,
  { kind: "stepStarted", step: 3, words: "Writing the answer", role: "planner" },
  { kind: "verified", verification: { verified: true, supported: 2, unsupported: 0 } },
  { kind: "outcome", ending: "delivered", words: "answered with 2 sources" },
];

export const made: MadeView = {
  checks: [
    { name: "Sources", passed: true, words: "All 2 statements are backed by what it read." },
    { name: "Files it opened", passed: true, words: "All 13 opened without a problem." },
    { name: "Sensitivity", passed: true, words: "Nothing Private left this computer." },
    { name: "Internet access", passed: true, words: "Offline. No web search and no web pages." },
  ],
  reading: {
    words: "Read in full: everything the question rests on.",
    inFull: ["Board minutes, 14 March.md", "Email from the Director, 14 March.eml"],
    inParts: [],
    searchedOnly: ["Note to the lenders, May.txt"],
    notRead: [],
  },
  answeredBy: [{ role: "planner", model: "qwen3.8:27b", host: "studio.local:11434" }],
  harness: "3f9a12c",
  ranWith: ["System One first: on (default)", "Routing: records only (yours)", "Locate: not served"],
  coverage: [
    "16 passages in 13 documents are indexed by their words.",
    "16 of 16 passages are embedded for search by meaning.",
    "12 of 16 passages are read closely, for the things and links each holds.",
    "4 passages wait to be read closely.",
  ],
};

export const verifiedAnswer: AnswerView = {
  claims: [
    {
      text: "The opening was postponed because cover for the loaned works could not be confirmed in time.",
      citations: [
        {
          doc: "Board minutes, 14 March.md",
          start: 412,
          end: 530,
          snippet: "the insurer could not confirm cover for the loaned works before the opening",
        },
      ],
      supported: true,
    },
    {
      text: "The Director decided to move the opening to June.",
      citations: [
        {
          doc: "Email from the Director, 14 March.eml",
          start: 88,
          end: 141,
          snippet: "I have decided we will move the opening to June",
        },
      ],
      supported: true,
    },
  ],
  caveats: [],
  verification: { verified: true, supported: 2, unsupported: 0 },
  made,
};

export const caveatAnswer: AnswerView = {
  claims: [
    verifiedAnswer.claims[1],
    {
      text: "The new opening date is 21 June.",
      citations: [
        { doc: "Note to the lenders, May.txt", start: 10, end: 52, snippet: "we now expect to open on 21 June" },
      ],
      supported: false,
    },
  ],
  caveats: ["The new opening date rests on a note that was only searched, never read in full."],
  verification: { verified: false, supported: 1, unsupported: 1 },
  made: {
    ...made,
    checks: [
      { name: "Sources", passed: false, words: "1 of 2 statements are backed by what it read. 1 isn't: see below." },
      ...made.checks.slice(1),
    ],
  },
};
