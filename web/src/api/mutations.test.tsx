import { QueryClientProvider } from "@tanstack/react-query";
import { renderHook, waitFor } from "@testing-library/react";
import { HttpResponse, http } from "msw";
import type { ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import { useJobAction } from "./mutations";
import { keys } from "./queries";
import type { Queue } from "./types";
import { createQueryClient } from "~/router";
import { queue, queueSlots } from "~/mocks/fixtures";
import { server } from "~/mocks/node";
import { toastManager } from "~/lib/toast-store";

describe(useJobAction, () => {
  it("rolls back and reports a bare {status:false}", async () => {
    // SABnzbd answers change_cat with {"status": false} and no error text when nothing changed.
    server.use(http.post("*/api", () => HttpResponse.json({ status: false })));
    const client = createQueryClient();
    const key = [...keys.queue(), { start: 0, limit: 50, search: "" }];
    const before = queue(queueSlots(), false);
    client.setQueryData<Queue>(key, before);
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    );
    const add = vi.spyOn(toastManager, "add");
    const { result } = renderHook(() => useJobAction(), { wrapper });

    result.current.mutate({ kind: "category", ids: ["SABnzbd_nzo_fjordline"], category: "tv" });

    await waitFor(() => {
      expect(result.current.status).toBe("error");
    });

    expect(client.getQueryData<Queue>(key)?.slots[1]?.cat).toBe("movies");
    expect(add).toHaveBeenCalledWith(expect.objectContaining({ description: "change_cat failed" }));
  });
});
