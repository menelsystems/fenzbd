import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { AddNzbDialog } from "./AddNzbDialog";
import { HttpResponse, http } from "msw";
import { state } from "~/mocks/handlers";
import { server } from "~/mocks/node";
import { renderWithProviders } from "~/test/render";

describe(AddNzbDialog, () => {
  it("adds by URL", async () => {
    const user = userEvent.setup();
    const onClose = vi.fn<() => void>();
    renderWithProviders(<AddNzbDialog initialFiles={[]} onClose={onClose} />);
    await user.click(await screen.findByRole("tab", { name: "URL" }));
    await user.type(screen.getByRole("textbox", { name: "URL" }), "https://indexer.example/get/1.nzb");
    await user.click(screen.getByRole("button", { name: "Add" }));
    await waitFor(() => {
      expect(onClose).toHaveBeenCalledTimes(1);
    });

    expect(state.calls).toContain("addurl https://indexer.example/get/1.nzb");
  });

  it("uploads dropped files", async () => {
    const user = userEvent.setup();
    const file = new File(["<nzb/>"], "show.nzb", { type: "application/x-nzb" });
    const uploads: string[] = [];
    // Jsdom's multipart bodies are opaque to undici, so check the request shape instead.
    server.use(
      http.post("*/api/v1/queue", ({ request }) => {
        uploads.push(String(request.headers.get("content-type")));
        return HttpResponse.json({ ids: ["SABnzbd_nzo_x"] }, { status: 201 });
      }),
    );
    renderWithProviders(<AddNzbDialog initialFiles={[file]} onClose={vi.fn<() => void>()} />);

    await expect(screen.findByText("show.nzb")).resolves.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Add" }));
    await waitFor(() => {
      expect(uploads[0]).toMatch(/^multipart\/form-data/u);
    });
  });
});
