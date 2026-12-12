import { QueryClientProvider } from "@tanstack/react-query";
import { renderHook, waitFor } from "@testing-library/react";
import { HttpResponse, http } from "msw";
import type { ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import { useJobAction } from "./mutations";
import { keys } from "./queries";
import type { QueuePage } from "./types";
import { createQueryClient } from "~/router";
import { queueJobs, queuePage } from "~/mocks/fixtures";
import { server } from "~/mocks/node";
import { toastManager } from "~/lib/toast-store";

describe(useJobAction, () => {
  it("rolls back and reports the API's error message", async () => {
    server.use(
      http.post("*/api/v1/queue/bulk", () =>
        HttpResponse.json({ error: { code: "bad_request", message: "unknown category" } }, { status: 400 }),
      ),
    );
    const client = createQueryClient();
    const key = [...keys.queue(), { offset: 0, limit: 50, search: "" }];
    const before = queuePage(queueJobs());
    client.setQueryData<QueuePage>(key, before);
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    );
    const add = vi.spyOn(toastManager, "add");
    const { result } = renderHook(() => useJobAction(), { wrapper });

    result.current.mutate({ kind: "category", ids: ["SABnzbd_nzo_fjordline"], category: "tv" });

    await waitFor(() => {
      expect(result.current.status).toBe("error");
    });

    expect(client.getQueryData<QueuePage>(key)?.items[1]?.category).toBe("movies");
    expect(add).toHaveBeenCalledWith(expect.objectContaining({ description: "unknown category" }));
  });
});
