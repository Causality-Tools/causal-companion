// A test may read a file that lies outside the window's folder, such as NOTICE or the graph's ontology (S293).
// Node's own types are not installed, so the one call such a test makes is declared here. The window itself
// never imports it: the no-logic lint refuses any import but React and the window's own files.
declare module "node:fs" {
  export function readFileSync(path: URL, encoding: "utf8"): string;
}
