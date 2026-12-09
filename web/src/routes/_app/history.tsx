import { createFileRoute } from "@tanstack/react-router";
import { HistoryPage } from "~/components/history/HistoryPage";
import { validateListSearch } from "~/lib/search";

export const Route = createFileRoute("/_app/history")({
  validateSearch: validateListSearch,
  component: HistoryPage,
  head: () => ({ meta: [{ title: "History · fenzbd" }] }),
});
