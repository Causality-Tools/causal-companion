import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { FailureNotice } from "./FailureNotice";

describe("failures and checks", () => {
  it("a failure shows what happened and what to do, never the problem type alone", () => {
    render(
      <FailureNotice
        failure={{ problem: "store/newer-than-app", message: "This file was written by a newer version of the app.", nextStep: "Update the app to open this project." }}
      />,
    );
    const alert = screen.getByRole("alert");
    expect(screen.getByText("This file was written by a newer version of the app.")).toBeTruthy();
    expect(screen.getByText("Update the app to open this project.")).toBeTruthy();
    expect(alert.textContent).not.toContain("store/newer-than-app");
  });
});
