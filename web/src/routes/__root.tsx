import type { QueryClient } from "@tanstack/react-query";
import { createRootRouteWithContext } from "@tanstack/react-router";
import { NotFound, RootDocument, RootOutlet } from "~/components/layout/RootDocument";
import appCss from "~/styles.css?url";

const FAVICON =
  "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 22 22'%3E%3Crect width='22' height='22' rx='5' fill='%230F1113'/%3E%3Crect x='1.5' y='1.5' width='19' height='19' rx='4.5' fill='none' stroke='%23E8EAEC' stroke-width='1.5'/%3E%3Cpath d='M7 8h8M7 11h5M7 14h8' stroke='%23E8EAEC' stroke-width='1.5' stroke-linecap='round'/%3E%3C/svg%3E";

export const Route = createRootRouteWithContext<{ queryClient: QueryClient }>()({
  head: () => ({
    meta: [
      { charSet: "utf8" },
      { name: "viewport", content: "width=device-width, initial-scale=1, viewport-fit=cover" },
      { name: "referrer", content: "no-referrer" },
      { name: "color-scheme", content: "dark" },
      { name: "fenzbd-apikey", content: "{{APIKEY}}" },
      { name: "fenzbd-csrf", content: "{{CSRF}}" },
      { name: "fenzbd-base", content: "{{URLBASE}}" },
      { name: "fenzbd-login", content: "{{LOGIN}}" },
      { name: "fenzbd-message", content: "{{MESSAGE}}" },
      { title: "fenzbd" },
    ],
    links: [
      { rel: "stylesheet", href: appCss },
      { rel: "icon", href: FAVICON },
    ],
  }),
  shellComponent: RootDocument,
  component: RootOutlet,
  notFoundComponent: NotFound,
});
