import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { assert, describe, expect, it } from "vitest";
import { ServersSection } from "./ServersSection";
import { renderWithProviders } from "~/test/render";

describe(ServersSection, () => {
  it("lists configured servers with live state and tests one", async () => {
    const user = userEvent.setup();
    renderWithProviders(<ServersSection />, "/servers");

    await expect(
      screen.findByText("news.provider-a.example:563 · 50 conns · SSL · priority 0"),
    ).resolves.toBeInTheDocument();
    await expect(screen.findByText(/^481 too many connections — retry in/u)).resolves.toBeInTheDocument();

    const [edit] = screen.getAllByRole("button", { name: "Edit" });
    assert(edit);
    await user.click(edit);
    const dialog = screen.getByRole("dialog", { name: "Provider A" });
    await user.click(within(dialog).getByRole("button", { name: "Test" }));

    await expect(within(dialog).findByText("Connection Successful!")).resolves.toBeInTheDocument();
  });
});
