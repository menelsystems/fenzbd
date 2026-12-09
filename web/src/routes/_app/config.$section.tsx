import { createFileRoute, notFound } from "@tanstack/react-router";
import { ConfigSectionPage } from "~/components/config/ConfigSectionPage";
import { isConfigSection } from "~/components/config/registry";

export const Route = createFileRoute("/_app/config/$section")({
  params: {
    parse: ({ section }) => {
      if (!isConfigSection(section)) {
        // oxlint-disable-next-line typescript/only-throw-error -- TanStack Router signals not-found by throwing
        throw notFound();
      }
      return { section };
    },
    stringify: ({ section }) => ({ section }),
  },
  component: ConfigSectionPage,
});
