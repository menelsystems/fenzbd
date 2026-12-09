import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { QueuePage } from "./QueuePage";
import { state } from "~/mocks/handlers";
import { renderWithProviders } from "~/test/render";

const FJORD = "Fjordline.2019.2160p.UHD.BluRay.x265-ORCA";
const TERN = "Arctic.Tern.Migration.2022.1080p.BluRay.x264-SKUA";

describe(QueuePage, () => {
  it("lists jobs", async () => {
    renderWithProviders(<QueuePage />, "/queue");
    const list = await screen.findByRole("list", { name: "Queue" });

    expect(within(list).getAllByRole("listitem")).toHaveLength(6);
    expect(screen.getByRole("button", { name: FJORD })).toBeInTheDocument();
  });

  it("deletes selected jobs in bulk, optimistically", async () => {
    const user = userEvent.setup();
    renderWithProviders(<QueuePage />, "/queue");
    await user.click(await screen.findByRole("checkbox", { name: `Select ${FJORD}` }));
    await user.click(screen.getByRole("checkbox", { name: `Select ${TERN}` }));
    const bar = screen.getByRole("toolbar", { name: "Selected jobs" });

    expect(within(bar).getByText("2 selected")).toBeInTheDocument();

    await user.click(within(bar).getByRole("button", { name: "Delete" }));
    const dialog = screen.getByRole("dialog", { name: "Delete 2 jobs" });
    await user.click(within(dialog).getByRole("button", { name: "Delete" }));

    expect(screen.queryByRole("button", { name: FJORD })).not.toBeInTheDocument();

    await waitFor(() => {
      expect(state.calls).toContain("queue delete SABnzbd_nzo_fjordline,SABnzbd_nzo_tern");
    });
  });

  it("pauses one job", async () => {
    const user = userEvent.setup();
    renderWithProviders(<QueuePage />, "/queue");
    await user.click(await screen.findByRole("button", { name: `Pause ${FJORD}` }));

    await expect(screen.findByRole("button", { name: `Resume ${FJORD}` })).resolves.toBeInTheDocument();
    expect(state.calls).toContain("queue pause SABnzbd_nzo_fjordline");
  });

  it("reorders with the keyboard", async () => {
    const user = userEvent.setup();
    renderWithProviders(<QueuePage />, "/queue");
    const grip = await screen.findByRole("button", { name: `Reorder ${TERN}: arrow keys` });
    grip.focus();
    await user.keyboard("{ArrowUp}");
    await waitFor(() => {
      expect(state.calls).toContain("switch SABnzbd_nzo_tern 2");
    });

    expect(screen.getByRole("status")).toHaveTextContent(`${TERN} moved to position 3`);
  });

  it("opens the job drawer with files", async () => {
    const user = userEvent.setup();
    renderWithProviders(<QueuePage />, "/queue");
    await user.click(await screen.findByRole("button", { name: "Saltmarsh.S01E04.1080p.WEB.h264-KESTREL" }));
    const drawer = screen.getByRole("dialog", { name: "Saltmarsh.S01E04.1080p.WEB.h264-KESTREL" });

    await expect(within(drawer).findByText("saltmarsh.s01e04.part01.rar")).resolves.toBeInTheDocument();
  });
});
