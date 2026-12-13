import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { assert, describe, expect, it } from "vitest";
import { SettingsPageView } from "./SettingsPageView";
import { findPage } from "./settings-model";
import { state } from "~/mocks/handlers";
import { renderWithProviders } from "~/test/render";

describe("named collections", () => {
  it("keeps dots in item names when saving", async () => {
    const user = userEvent.setup();
    const page = findPage("categories");
    assert(page);
    renderWithProviders(<SettingsPageView page={page} />, "/config/categories");
    await user.click(await screen.findByRole("button", { name: "Add category" }));
    const dialog = screen.getByRole("dialog", { name: "Add category" });
    await user.type(within(dialog).getByRole("textbox", { name: "Name" }), "tv.4k");
    await user.type(within(dialog).getByRole("textbox", { name: "Folder" }), "TV");
    await user.click(within(dialog).getByRole("button", { name: "Save" }));

    await expect(screen.findByText("tv.4k")).resolves.toBeInTheDocument();
    expect(state.calls.at(-1)).toBe('settings {"categories":{"tv.4k":{"dir":"TV"}}}');
  });
});
