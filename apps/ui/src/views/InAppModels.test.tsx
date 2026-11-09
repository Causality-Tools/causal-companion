import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

const offers = [
  {
    id: "embed-1",
    name: "Qwen3-Embedding-0.6B (fp32)",
    purpose: "Compares your documents by meaning on this computer.",
    size: "2.4 GB",
    licence: "Apache-2.0",
    here: false,
  },
  {
    id: "limited-1",
    name: "A limited model",
    purpose: "Answers yes or no.",
    size: "1.1 GB",
    licence: "A community licence",
    licenceLimits: "not for products with more than 700 million users",
    here: true,
  },
];

vi.mock("../bindings", () => ({
  Channel: class {
    onmessage: ((f: unknown) => void) | null = null;
  },
  commands: {
    modelsOffered: vi.fn(() => Promise.resolve({ status: "ok", data: offers })),
    downloadModel: vi.fn(() => Promise.resolve(7)),
    cancelJob: vi.fn(() => Promise.resolve(true)),
  },
}));

import { commands } from "../bindings";
import { InAppModels } from "./InAppModels";

describe("Settings › On this computer (S018)", () => {
  it("shows each model's name, purpose, size and licence, and what a licence limits in plain words", async () => {
    render(<InAppModels />);
    const embed = await screen.findByRole("listitem", { name: "Qwen3-Embedding-0.6B (fp32)" });
    expect(within(embed).getByText(/2\.4 GB/)).toBeTruthy();
    expect(within(embed).getByText("Compares your documents by meaning on this computer.")).toBeTruthy();
    expect(within(embed).getByText("Licence: Apache-2.0")).toBeTruthy();
    expect(within(embed).queryByText(/limits use/)).toBeNull();
    const limited = screen.getByRole("listitem", { name: "A limited model" });
    expect(within(limited).getByText("Its licence limits use: not for products with more than 700 million users")).toBeTruthy();
    expect(within(limited).getByText("On this computer.")).toBeTruthy();
    expect(within(limited).queryByRole("button")).toBeNull();
  });

  it("downloads nothing until the person says yes to that model", async () => {
    render(<InAppModels />);
    fireEvent.click(await screen.findByRole("button", { name: "Download…" }));
    const ask = screen.getByRole("alertdialog", { name: "Download Qwen3-Embedding-0.6B (fp32)" });
    expect(within(ask).getByText(/2\.4 GB\? It comes through the app's own connection/)).toBeTruthy();
    expect(commands.downloadModel).not.toHaveBeenCalled();
    fireEvent.click(within(ask).getByRole("button", { name: "Cancel" }));
    expect(commands.downloadModel).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Download…" }));
    fireEvent.click(screen.getByRole("button", { name: "Download" }));
    await waitFor(() => expect(commands.downloadModel).toHaveBeenCalledWith("embed-1", expect.anything()));
  });
});
