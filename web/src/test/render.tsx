import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory, createRootRoute, createRouter } from "@tanstack/react-router";
import { render } from "@testing-library/react";
import { StrictMode } from "react";
import type { ReactElement } from "react";

export function testQueryClient(): QueryClient {
  return new QueryClient({
    defaultOptions: { queries: { retry: false, refetchInterval: false, gcTime: Number.POSITIVE_INFINITY } },
  });
}

/**
 * Renders `element` as the root route of a memory router, inside a fresh query client, under
 * StrictMode as `client.tsx` does (it double-invokes effects and refs, which has hidden bugs).
 */
export function renderWithProviders(element: ReactElement, path = "/") {
  const queryClient = testQueryClient();
  const rootRoute = createRootRoute({ component: () => element });
  const router = createRouter({
    routeTree: rootRoute,
    history: createMemoryHistory({ initialEntries: [path] }),
  });
  const view = render(
    <StrictMode>
      <QueryClientProvider client={queryClient}>
        <RouterProvider router={router} />
      </QueryClientProvider>
    </StrictMode>,
  );
  return { ...view, queryClient, router };
}
