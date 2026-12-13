import { createFileRoute } from "@tanstack/react-router";
import { overviewQuery, settingsFieldsQuery, settingsQuery } from "~/api/queries";
import { ServersSection } from "~/components/servers/ServersSection";

export const Route = createFileRoute("/_app/servers")({
  loader: ({ context }) =>
    Promise.all([
      context.queryClient.prefetchQuery(settingsQuery),
      context.queryClient.prefetchQuery(settingsFieldsQuery),
      context.queryClient.prefetchQuery(overviewQuery),
    ]),
  component: ServersSection,
  head: () => ({ meta: [{ title: "Servers · fenzbd" }] }),
});
