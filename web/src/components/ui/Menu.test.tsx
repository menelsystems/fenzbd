import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { Menu } from "./Menu";
import { renderWithProviders } from "~/test/render";

describe(Menu, () => {
  it("runs the chosen item and marks the current choice", async () => {
    const user = userEvent.setup();
    const top = vi.fn<() => void>();
    const high = vi.fn<() => void>();
    renderWithProviders(
      <Menu
        label="Job"
        trigger="…"
        triggerClassName=""
        items={[
          { kind: "item", label: "Move to top", onSelect: top },
          { kind: "heading", label: "Priority" },
          { kind: "item", label: "Normal", checked: true, onSelect: vi.fn<() => void>() },
          { kind: "item", label: "High", checked: false, onSelect: high },
          { kind: "item", label: "Custom…", onSelect: vi.fn<() => void>() },
        ]}
      />,
    );

    await user.click(await screen.findByRole("button", { name: "Job" }));

    await expect(screen.findByRole("menuitemradio", { name: "Normal" })).resolves.toHaveAttribute(
      "aria-checked",
      "true",
    );

    await user.click(screen.getByRole("menuitemradio", { name: "High" }));

    expect(high).toHaveBeenCalledTimes(1);

    await waitFor(() => {
      expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    });

    await user.click(screen.getByRole("button", { name: "Job" }));
    await screen.findByRole("menu");
    await user.keyboard("{ArrowDown}{Enter}");

    expect(top).toHaveBeenCalledTimes(1);
  });
});
