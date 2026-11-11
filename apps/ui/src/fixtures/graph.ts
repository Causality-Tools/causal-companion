// Test-only data, shaped by the bindings' types. Invented content; never imported by a production path.
import type { GraphSlice, WorkGraphView } from "../bindings";

export const slice: GraphSlice = {
  nodes: [
    { id: "n1", label: "The Director", kind: "person" },
    { id: "n2", label: "Opening postponed", kind: "event" },
    { id: "n3", label: "Cover not confirmed", kind: "event" },
    { id: "n4", label: "Board meeting, 14 March", kind: "event" },
    { id: "n5", label: "Board minutes, 14 March.md", kind: "document" },
  ],
  edges: [
    {
      id: "e1",
      from: "n1",
      to: "n2",
      kind: "decided",
      reason: "her email of 14 March says she decided to move the opening",
      evidence: [
        { doc: "Email from the Director, 14 March.eml", start: 88, end: 141, snippet: "I have decided we will move the opening to June" },
      ],
    },
    { id: "e2", from: "n3", to: "n2", kind: "caused", reason: "the minutes give the missing cover as the reason for the delay" },
    { id: "e3", from: "n4", to: "n2", kind: "agreed", reason: "the board voted to accept the new date" },
    { id: "e4", from: "n5", to: "n4", kind: "records", reason: "the minutes are the record of that meeting" },
  ],
};

/** The work view of one invented run over the slice above (S061): its steps, a decision, and what a step used. */
export const work: WorkGraphView = {
  nodes: [
    { id: "w1", run: "ask-1", kind: "step", words: "Plan (step 1)", reason: "find out why the opening moved", step: 1 },
    { id: "w2", run: "ask-1", kind: "step", words: "Look up (step 2)", reason: "check who decided", step: 2 },
    { id: "w3", run: "ask-1", kind: "decision", words: "System One chose answer", reason: "the question asks for an answer" },
  ],
  edges: [
    { id: "w1-0", from: "w1", to: "w2", link: "LED_TO", far: "Look up (step 2)", reason: "the plan named the lookup" },
    { id: "w1-1", from: "w1", to: "w3", link: "DECIDED_BY", far: "System One chose answer", reason: "the route came from it" },
    { id: "w2-2", from: "w2", to: "n1", link: "USED", far: "The Director", reason: "the lookup showed her" },
    { id: "w2-3", from: "w2", to: "n9", link: "USED", far: "The Registrar", reason: "the lookup showed him too" },
    { id: "w2-4", from: "w2", to: "e1", link: "USED", far: "The Director decided Opening postponed", reason: "the answer cites it" },
    { id: "w2-5", from: "w2", link: "USED", far: "a quoted source", reason: "the answer quotes it" },
  ],
  used: { nodes: [{ id: "n9", label: "The Registrar", kind: "person" }], edges: [] },
  runsLeftOut: 2,
};
