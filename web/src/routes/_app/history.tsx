import { createFileRoute } from "@tanstack/react-router";
import { historyQuery } from "~/api/queries";
import { HistoryPage } from "~/components/history/HistoryPage";
import { historyParams, validateListSearch } from "~/lib/search";

export const Route = createFileRoute("/_app/history")({
  validateSearch: validateListSearch,
  loaderDeps: ({ search }) => search,
  loader: ({ context, deps }) => context.queryClient.prefetchQuery(historyQuery(historyParams(deps))),
  component: HistoryPage,
  head: () => ({ meta: [{ title: "History · fenzbd" }] }),
});
