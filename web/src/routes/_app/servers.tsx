import { createFileRoute } from "@tanstack/react-router";
import { configQuery, overviewQuery } from "~/api/queries";
import { ServersSection } from "~/components/servers/ServersSection";

export const Route = createFileRoute("/_app/servers")({
  loader: ({ context }) =>
    Promise.all([
      context.queryClient.prefetchQuery(configQuery("servers")),
      context.queryClient.prefetchQuery(overviewQuery),
    ]),
  component: ServersSection,
  head: () => ({ meta: [{ title: "Servers · fenzbd" }] }),
});
