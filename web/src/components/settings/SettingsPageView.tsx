import { useQuery } from "@tanstack/react-query";
import { useParams } from "@tanstack/react-router";
import { CollectionSection } from "./CollectionSection";
import { SettingsForm } from "./SettingsForm";
import { findPage } from "./settings-model";
import type { SettingsPage } from "./settings-model";
import { itemLabel, summaryOf } from "./summaries";
import { settingsFieldsQuery, settingsQuery } from "~/api/queries";
import { ApiKeyPanel } from "~/components/config/ApiKeyPanel";
import { ServersSection } from "~/components/servers/ServersSection";
import { QueryState } from "~/components/ui/QueryState";

/** One settings page: its forms, then its collection. */
export function SettingsPageView({ page }: { page: SettingsPage }) {
  const { data: view, error, refetch } = useQuery(settingsQuery);
  const { data: groups, error: fieldsError } = useQuery(settingsFieldsQuery);
  if (!view || !groups) {
    return <QueryState error={error ?? fieldsError} onRetry={refetch} />;
  }
  const { collection } = page;
  return (
    <>
      {page.id === "general" ? <ApiKeyPanel /> : null}
      {page.groups.length > 0 ? (
        // Remounted per page, so unsaved edits don't carry over.
        <SettingsForm key={page.id} groups={groups} view={view} paths={page.groups} title={page.label} />
      ) : null}
      {collection === "servers" ? <ServersSection /> : null}
      {collection !== undefined && collection !== "servers" ? (
        <CollectionSection
          collection={collection}
          groups={groups}
          view={view}
          summary={summaryOf(collection)}
          label={(name, item) => itemLabel(collection, name, item)}
        />
      ) : null}
    </>
  );
}

/** The page for the `/config/$section` route. */
export function SettingsSectionPage() {
  const { section } = useParams({ from: "/_app/config/$section" });
  const page = findPage(section);
  return page ? <SettingsPageView page={page} /> : null;
}
