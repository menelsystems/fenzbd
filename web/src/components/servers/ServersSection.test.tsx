import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { ServersSection } from "./ServersSection";
import { renderWithProviders } from "~/test/render";

describe("ServersSection", () => {
  it("lists configured servers with live state and tests one", async () => {
    const user = userEvent.setup();
    renderWithProviders(<ServersSection />, "/servers");
    expect(await screen.findByText("news.provider-a.example:563 · 50 conns · SSL · priority 0")).toBeInTheDocument();
    expect(await screen.findByText(/^481 too many connections — retry in/u)).toBeInTheDocument();
    await user.click(screen.getAllByRole("button", { name: "Edit" })[0] ?? document.body);
    const dialog = screen.getByRole("dialog", { name: "Provider A" });
    await user.click(within(dialog).getByRole("button", { name: "Test" }));
    expect(await within(dialog).findByText("Connection Successful!")).toBeInTheDocument();
  });
});
