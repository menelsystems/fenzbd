import { createFileRoute, notFound } from "@tanstack/react-router";
import { CONFIG_SECTIONS, isConfigSection } from "~/components/config/ConfigSections";

function ConfigSectionPage() {
  const { section } = Route.useParams();
  const Section = CONFIG_SECTIONS[section].component;
  return <Section />;
}

export const Route = createFileRoute("/_app/config/$section")({
  params: {
    parse: ({ section }) => {
      if (!isConfigSection(section)) {
        // oxlint-disable-next-line typescript/only-throw-error -- TanStack Router not-found is thrown
        throw notFound();
      }
      return { section };
    },
    stringify: ({ section }) => ({ section }),
  },
  component: ConfigSectionPage,
});
