import { createFileRoute } from "@tanstack/react-router";
import { queueQuery } from "~/api/queries";
import { QueuePage } from "~/components/queue/QueuePage";
import { queueParams, validateListSearch } from "~/lib/search";

export const Route = createFileRoute("/_app/queue")({
  validateSearch: validateListSearch,
  loaderDeps: ({ search }) => search,
  loader: ({ context, deps }) => context.queryClient.prefetchQuery(queueQuery(queueParams(deps))),
  component: QueuePage,
  head: () => ({ meta: [{ title: "Queue · fenzbd" }] }),
});
