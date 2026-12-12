import { act, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { HttpResponse, http } from "msw";
import { describe, expect, it } from "vitest";
import { PauseControl } from "./PauseControl";
import { keys } from "~/api/queries";
import type { Overview } from "~/api/types";
import { state } from "~/mocks/handlers";
import { server } from "~/mocks/node";
import { renderWithProviders } from "~/test/render";

function deferred() {
  const settle: { resolve?: (value: null) => void } = {};
  // oxlint-disable-next-line promise/avoid-new -- a test needs a promise it settles by hand
  const promise = new Promise<null>((resolve) => {
    settle.resolve = resolve;
  });
  return {
    promise,
    resolve: (value: null) => {
      settle.resolve?.(value);
    },
  };
}

describe(PauseControl, () => {
  it("stays paused while a poll lands before the server applies the pause", async () => {
    const user = userEvent.setup();
    const held = deferred();
    // The pause is the only POST here; reads (the overview poll) still go to the default handlers.
    server.use(
      http.post("*/api", async () => {
        await held.promise;
        state.paused = true;
        return HttpResponse.json({ status: true });
      }),
    );
    const { queryClient } = renderWithProviders(<PauseControl />);
    await user.click(await screen.findByRole("button", { name: "Pause" }));

    expect(screen.getByRole("button", { name: /^Resume/u })).toBeInTheDocument();

    // A poll that still sees the server unpaused; observers are notified on a later tick.
    await act(async () => {
      await queryClient.refetchQueries({ queryKey: keys.overview() });
      const tick = deferred();
      setTimeout(tick.resolve, 0, null);
      await tick.promise;
    });

    expect(queryClient.getQueryData<Overview>(keys.overview())).toMatchObject({ paused: false });
    expect(screen.getByRole("button", { name: /^Resume/u })).toBeInTheDocument();

    held.resolve(null);
    await waitFor(() => {
      expect(queryClient.getQueryData<Overview>(keys.overview())).toMatchObject({ paused: true });
    });

    expect(screen.getByRole("button", { name: /^Resume/u })).toBeInTheDocument();
  });

  it("reverts when the pause fails", async () => {
    const user = userEvent.setup();
    server.use(http.post("*/api", () => HttpResponse.json({ status: false, error: "nope" })));
    renderWithProviders(<PauseControl />);
    await user.click(await screen.findByRole("button", { name: "Pause" }));

    await expect(screen.findByRole("button", { name: "Pause" })).resolves.toBeInTheDocument();
  });
});
