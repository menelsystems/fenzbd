import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { FlatSectionForm } from "./FlatSectionForm";
import { GENERAL_SPECS } from "./sections";
import { keys } from "~/api/queries";
import { state } from "~/mocks/handlers";
import { renderWithProviders } from "~/test/render";

describe(FlatSectionForm, () => {
  it("keeps unsaved edits across a refetch and saves only what changed", async () => {
    const user = userEvent.setup();
    const { queryClient } = renderWithProviders(
      <FlatSectionForm section="misc" title="General" specs={GENERAL_SPECS} />,
    );
    const field = await screen.findByRole("textbox", { name: "Complete folder" });
    await user.clear(field);
    await user.type(field, "/srv/done");
    await queryClient.refetchQueries({ queryKey: keys.configSection("misc") });

    expect(screen.getByRole("textbox", { name: "Complete folder" })).toHaveValue("/srv/done");

    await user.click(screen.getByRole("button", { name: "Save 1" }));
    await waitFor(() => {
      expect(state.calls.filter((call) => call.startsWith("set_config"))).toStrictEqual(["set_config /srv/done"]);
    });
  });
});
