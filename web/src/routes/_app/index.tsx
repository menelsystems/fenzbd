import { createFileRoute } from "@tanstack/react-router";
import { OverviewPage } from "~/components/overview/OverviewPage";

export const Route = createFileRoute("/_app/")({
  component: OverviewPage,
  head: () => ({ meta: [{ title: "Overview · fenzbd" }] }),
});
