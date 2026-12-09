import { createFileRoute } from "@tanstack/react-router";
import { ServersSection } from "~/components/servers/ServersSection";

export const Route = createFileRoute("/_app/servers")({
  component: ServersSection,
  head: () => ({ meta: [{ title: "Servers · fenzbd" }] }),
});
