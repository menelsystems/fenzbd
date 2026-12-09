import { createFileRoute } from "@tanstack/react-router";
import { QueuePage } from "~/components/queue/QueuePage";
import { validateListSearch } from "~/lib/search";

export const Route = createFileRoute("/_app/queue")({
  validateSearch: validateListSearch,
  component: QueuePage,
  head: () => ({ meta: [{ title: "Queue · fenzbd" }] }),
});
