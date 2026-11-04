import type { Checked } from "../bindings";

// A passing check, shown calmly with what was checked.
export function CheckNotice({ checked }: { checked: Checked }) {
  return (
    <p role="status" className="check-notice">
      Checked. {checked.what}
    </p>
  );
}
