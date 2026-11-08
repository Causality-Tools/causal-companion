import { Component, type ReactNode } from "react";
import { FailureNotice } from "./FailureNotice";

/** A pane whose content fails shows the failure in that pane; the rest of the window still works (S164). */
export class PaneBoundary extends Component<{ name: string; children: ReactNode }, { failed: string | null }> {
  state = { failed: null as string | null };

  static getDerivedStateFromError(e: unknown) {
    return { failed: String(e) };
  }

  render() {
    if (this.state.failed === null) return this.props.children;
    return (
      <div className="pane-failed">
        <FailureNotice
          failure={{
            problem: "window/pane-failed",
            message: `The ${this.props.name} could not be shown: ${this.state.failed}`,
            nextStep: "The rest of the window still works. Close and open this pane again; if it keeps happening, report it.",
          }}
        />
        <button type="button" onClick={() => this.setState({ failed: null })}>
          Try again
        </button>
      </div>
    );
  }
}
