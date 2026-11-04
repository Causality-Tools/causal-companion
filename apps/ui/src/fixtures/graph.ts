// Test-only data, shaped by the bindings' types. Invented content; never imported by a production path.
import type { GraphSlice } from "../bindings";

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
