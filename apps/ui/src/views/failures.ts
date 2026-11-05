import type { Failure } from "../bindings";

/** The failure shown when a command could not be asked at all: the core did not answer. */
export function notAnswering(what: string, e: unknown): Failure {
  return {
    problem: "window/core-not-answering",
    message: `${what}: ${String(e)}`,
    nextStep: "Try again; if it keeps happening, restart the app.",
  };
}
