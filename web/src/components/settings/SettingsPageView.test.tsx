import { screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { assert, describe, expect, it } from "vitest";
import { SettingsPageView } from "./SettingsPageView";
import { findPage } from "./settings-model";
import { state } from "~/mocks/handlers";
import { renderWithProviders } from "~/test/render";

describe(SettingsPageView, () => {
  it("renders fields from the schema and saves only what changed", async () => {
    const user = userEvent.setup();
    const page = findPage("downloads");
    assert(page);
    renderWithProviders(<SettingsPageView page={page} />, "/config/downloads");
    const tries = await screen.findByRole("spinbutton", { name: "Article tries" });

    expect(screen.getByText("Tries per article across all servers.")).toBeInTheDocument();

    await user.clear(tries);
    await user.type(tries, "5");
    await user.click(screen.getByRole("button", { name: "Save 1" }));

    await expect(screen.findByRole("button", { name: "Save" })).resolves.toBeInTheDocument();
    expect(state.calls.at(-1)).toBe('settings {"downloads":{"max_article_tries":5}}');
  });

  it("locks settings the environment sets", async () => {
    const page = findPage("general");
    assert(page);
    renderWithProviders(<SettingsPageView page={page} />, "/config/general");
    const port = await screen.findByRole("spinbutton", { name: "Port" });

    expect(port).toBeDisabled();
    expect(screen.getByText("Set by FENZBD_WEB__PORT")).toBeInTheDocument();
  });
});
