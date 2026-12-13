import { createFileRoute, notFound } from "@tanstack/react-router";
import { settingsFieldsQuery, settingsQuery } from "~/api/queries";
import { SettingsSectionPage } from "~/components/settings/SettingsPageView";
import { findPage } from "~/components/settings/settings-model";

export const Route = createFileRoute("/_app/config/$section")({
  params: {
    parse: ({ section }) => {
      if (findPage(section) === undefined) {
        // oxlint-disable-next-line typescript/only-throw-error -- TanStack Router signals not-found by throwing
        throw notFound();
      }
      return { section };
    },
    stringify: ({ section }) => ({ section }),
  },
  loader: ({ context }) =>
    Promise.all([
      context.queryClient.prefetchQuery(settingsQuery),
      context.queryClient.prefetchQuery(settingsFieldsQuery),
    ]),
  component: SettingsSectionPage,
});
