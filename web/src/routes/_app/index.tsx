import { createFileRoute } from "@tanstack/react-router";
import { overviewQuery } from "~/api/queries";
import { OverviewPage } from "~/components/overview/OverviewPage";

export const Route = createFileRoute("/_app/")({
  // The prefetch never throws: a failed fetch shows in the page, not as a route error.
  loader: ({ context }) => context.queryClient.prefetchQuery(overviewQuery),
  component: OverviewPage,
  head: () => ({ meta: [{ title: "Overview · fenzbd" }] }),
});
