import { createFileRoute } from "@tanstack/react-router";
import { ConfigLayout } from "~/components/config/ConfigLayout";

export const Route = createFileRoute("/_app/config")({
  component: ConfigLayout,
  head: () => ({ meta: [{ title: "Config · fenzbd" }] }),
});
