import { MutationCache, QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createRouter } from "@tanstack/react-router";
import type { ReactNode } from "react";
import { runtime } from "./api/runtime";
import { routeTree } from "./routeTree.gen";
import { errorMessage, toast } from "./lib/toast-store";

export function createQueryClient(): QueryClient {
  return new QueryClient({
    defaultOptions: {
      queries: { retry: 1, staleTime: 500, refetchOnWindowFocus: true },
    },
    mutationCache: new MutationCache({
      onError: (error) => {
        toast(errorMessage(error), "error");
      },
    }),
  });
}

export function getRouter() {
  const queryClient = createQueryClient();
  function Wrap({ children }: { children: ReactNode }) {
    return <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>;
  }
  return createRouter({
    routeTree,
    basepath: runtime().base || "/",
    context: { queryClient },
    defaultPreload: "intent",
    scrollRestoration: true,
    Wrap,
  });
}

declare module "@tanstack/react-router" {
  // oxlint-disable-next-line typescript/consistent-type-definitions -- module augmentation needs an interface
  interface Register {
    router: ReturnType<typeof getRouter>;
  }
}
