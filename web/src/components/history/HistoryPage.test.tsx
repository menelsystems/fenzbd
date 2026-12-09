import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { HistoryPage } from "./HistoryPage";
import { state } from "~/mocks/handlers";
import { renderWithProviders } from "~/test/render";

const FAILED = "Quiet.Orchard.S02E01.2160p.WEB.h265-STARLING";

describe(HistoryPage, () => {
  it("expands the stage log", async () => {
    const user = userEvent.setup();
    renderWithProviders(<HistoryPage />, "/history");
    const row = await screen.findByRole("button", { name: /Kelp\.Forest/u });

    expect(row).toHaveAttribute("aria-expanded", "false");

    await user.click(row);

    expect(row).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByText("Unpacked 1 files/folders in 12 seconds")).toBeInTheDocument();
  });

  it("filters by status and retries a failed job", async () => {
    const user = userEvent.setup();
    renderWithProviders(<HistoryPage />, "/history");
    await user.click(await screen.findByRole("button", { name: "Failed" }));
    await waitFor(() => {
      expect(screen.getAllByRole("listitem")).toHaveLength(1);
    });
    await user.click(screen.getByRole("button", { name: new RegExp(FAILED, "u") }));
    await user.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => {
      expect(state.calls).toContain("retry SABnzbd_nzo_hist2");
    });
  });
});
