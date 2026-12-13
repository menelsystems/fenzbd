import { screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { Dialog } from "./Dialog";
import { TextField } from "./fields";
import { renderWithProviders } from "~/test/render";

describe(Dialog, () => {
  it("starts in the first text field", async () => {
    renderWithProviders(
      <Dialog title="Speed limit" onClose={vi.fn<() => void>()}>
        <TextField label="Limit" name="limit" />
      </Dialog>,
    );
    const field = await screen.findByRole("textbox", { name: "Limit" });

    await waitFor(() => {
      expect(field).toHaveFocus();
    });
  });
});
