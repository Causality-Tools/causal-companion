// A tool call in plain words: the tool's name as a verb, with its main argument. The core sends the call's
// arguments as JSON in `summary`; the raw arguments stay behind the row's Details.

type Args = Record<string, unknown>;

const str = (v: unknown): string | null => (typeof v === "string" && v !== "" ? v : null);
const list = (v: unknown): string | null =>
  Array.isArray(v) && v.length > 0 ? v.filter((x) => typeof x === "string").join(", ") : null;
const page = (a: Args): string => (typeof a.page === "number" && a.page > 1 ? `, page ${a.page}` : "");

/** A handle the run's models work with (N3, E2, ev_4, P2, out_1): never shown to a person (S251). */
const HANDLE = /^(?:[NEP]\d+|ev_\d+|out_\d+)$/;
/** A name as the person knows it, or `otherwise` where the call gave a handle or nothing. */
const named = (v: unknown, otherwise: string): string => {
  const s = str(v);
  return s && !HANDLE.test(s) ? s : otherwise;
};
const count = (n: number, one: string, many: string): string => (n === 1 ? `1 ${one}` : `${n} ${many}`);

/** A call's words in two parts: the verb as done and as asked, then what it was done to. */
type Said = [done: string, asked: string, what: string];

const WORDS: Record<string, (a: Args) => Said> = {
  search_project: (a) => ["Searched", "search", str(a.query) ? `the documents for '${a.query}'` : "the documents"],
  read_document: (a) => ["Read", "read", str(a.path) ? `${a.path}${page(a)}` : "a document"],
  resolve: (a) => ["Looked up", "look up", str(a.name) ? `'${a.name}'` : "a name"],
  neighbourhood: (a) => {
    const types = list(a.types);
    return ["Looked at", "look at", `what is linked to ${named(a.node, "a thing in the map")}${types ? ` (${types.toLowerCase()})` : ""}`];
  },
  causal_paths: (a) => ["Traced", "trace", `what led from ${named(a.from, "one thing in the map")} to ${named(a.to, "another")}`],
  timeline: (a) => {
    const around = str(a.around) && !HANDLE.test(String(a.around)) ? ` around ${a.around}` : "";
    const from = str(a.from) ? ` from ${a.from}` : "";
    const to = str(a.to) ? ` to ${a.to}` : "";
    return ["Put", "put", `events in date order${around}${from}${to}`];
  },
  evidence: (a) => {
    const of = Array.isArray(a.of) ? a.of.filter((x) => typeof x === "string") : [];
    if (of.length === 0) return ["Checked", "check", "the evidence"];
    const quotes = of.every((x) => /^ev_\d+$/.test(x));
    return ["Checked", "check", `the evidence for ${quotes ? count(of.length, "quote", "quotes") : count(of.length, "thing in the map", "things in the map")}`];
  },
  codex: (a) => {
    if (a.op === "page") return ["Read", "read", str(a.path) ? `the Wiki page ${a.path}` : "a Wiki page"];
    if (a.op === "search") return ["Searched", "search", str(a.query) ? `the Wiki for '${a.query}'` : "the Wiki"];
    if (a.op === "list") return ["Listed", "list", "the Wiki pages"];
    return ["Read", "read", "the Wiki's index"];
  },
};

/** The tool's name in words, for a tool the window has no words for. */
export function toolName(name: string): string {
  return name.replace(/_/g, " ");
}

function said(name: string, summary: string): Said | null {
  let args: unknown = null;
  try {
    args = JSON.parse(summary);
  } catch {
    args = null;
  }
  const words = WORDS[name];
  // Arguments too long for the row arrive cut, so they no longer read as JSON: the call is then said without them.
  if (args === null && summary.startsWith("{")) args = {};
  if (args !== null && typeof args === "object" && !Array.isArray(args)) return words ? words(args as Args) : ["Used", "use", toolName(name)];
  return null;
}

/** A tool call as a person reads it. Arguments that are not a JSON object are shown as the core sent them. */
export function toolWords(name: string, summary: string): string {
  const s = said(name, summary);
  return s ? `${s[0]} ${s[2]}` : `Used ${toolName(name)}: ${summary}`;
}

/** A lookup that failed, as a person reads it (S251): what could not be done, and why, in the core's words. */
export function toolFailedWords(name: string, summary: string, why: string): string {
  const s = said(name, summary);
  return `Couldn't ${s ? `${s[1]} ${s[2]}` : `use ${toolName(name)}`}: ${why}`;
}

/** The Wiki page a step's tool call read, when it read one by its path (S062): what the step opens. */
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
