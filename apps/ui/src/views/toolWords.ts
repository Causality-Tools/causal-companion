// A tool call in plain words: the tool's name as a verb, with its main argument. The core sends the call's
// arguments as JSON in `summary`; the raw arguments stay behind the row's Details.

type Args = Record<string, unknown>;

const str = (v: unknown): string | null => (typeof v === "string" && v !== "" ? v : null);
const list = (v: unknown): string | null =>
  Array.isArray(v) && v.length > 0 ? v.filter((x) => typeof x === "string").join(", ") : null;
const page = (a: Args): string => (typeof a.page === "number" && a.page > 1 ? `, page ${a.page}` : "");

const WORDS: Record<string, (a: Args) => string> = {
  search_project: (a) => (str(a.query) ? `Searched the documents for '${a.query}'` : "Searched the documents"),
  read_document: (a) => (str(a.path) ? `Read ${a.path}${page(a)}` : "Read a document"),
  resolve: (a) => (str(a.name) ? `Looked up '${a.name}'` : "Looked up a name"),
  neighbourhood: (a) => {
    const types = list(a.types);
    return `Looked at what is linked to ${str(a.node) ?? "a node"}${types ? ` (${types.toLowerCase()})` : ""}`;
  },
  causal_paths: (a) => `Traced what led from ${str(a.from) ?? "one node"} to ${str(a.to) ?? "another"}`,
  timeline: (a) => {
    const around = str(a.around) ? ` around ${a.around}` : "";
    const from = str(a.from) ? ` from ${a.from}` : "";
    const to = str(a.to) ? ` to ${a.to}` : "";
    return `Put events in date order${around}${from}${to}`;
  },
  evidence: (a) => (list(a.of) ? `Checked the evidence for ${list(a.of)}` : "Checked the evidence"),
  codex: (a) => {
    if (a.op === "page") return str(a.path) ? `Read the Codex page ${a.path}` : "Read a Codex page";
    if (a.op === "search") return str(a.query) ? `Searched the Codex for '${a.query}'` : "Searched the Codex";
    if (a.op === "list") return "Listed the Codex pages";
    return "Read the case index";
  },
};

/** The tool's name in words, for a tool the window has no words for. */
export function toolName(name: string): string {
  return name.replace(/_/g, " ");
}

/** A tool call as a person reads it. Arguments that are not a JSON object are shown as the core sent them. */
export function toolWords(name: string, summary: string): string {
  let args: unknown = null;
  try {
    args = JSON.parse(summary);
  } catch {
    args = null;
  }
  const words = WORDS[name];
  if (args !== null && typeof args === "object" && !Array.isArray(args)) {
    return words ? words(args as Args) : `Used ${toolName(name)}`;
  }
  return `Used ${toolName(name)}: ${summary}`;
}

/** The Codex page a step's tool call read, when it read one by its path (S062): what the step opens. */
export function codexPageRead(name: string, summary: string): string | null {
  if (name !== "codex") return null;
  try {
    const a: unknown = JSON.parse(summary);
    if (a === null || typeof a !== "object" || Array.isArray(a)) return null;
    const args = a as Args;
    return args.op === "page" ? str(args.path) : null;
  } catch {
    return null;
  }
}
