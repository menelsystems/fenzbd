import { ApiKeyPanel } from "./ApiKeyPanel";
import { FlatSectionForm } from "./FlatSectionForm";
import { ListSection } from "./ListSection";
import { ScheduleSection } from "./ScheduleSection";
import {
  CATEGORY_DEFAULTS,
  CATEGORY_SPECS,
  EMAIL_SPECS,
  GENERAL_SPECS,
  NOTIFIER_SECTIONS,
  RSS_DEFAULTS,
  RSS_SPECS,
  categoryItemLabel,
  categorySummary,
  rssSummary,
} from "./sections";
import { ServersSection } from "~/components/servers/ServersSection";

export function GeneralConfig() {
  return (
    <>
      <FlatSectionForm section="misc" title="General" specs={GENERAL_SPECS} />
      <ApiKeyPanel />
    </>
  );
}

export function CategoriesConfig() {
  return (
    <ListSection
      section="categories"
      title="Categories"
      noun="category"
      specs={CATEGORY_SPECS}
      defaults={CATEGORY_DEFAULTS}
      summary={categorySummary}
      label={categoryItemLabel}
      protectedNames={["*"]}
    />
  );
}

export function RssConfig() {
  return <ListSection section="rss" title="RSS" noun="feed" specs={RSS_SPECS} defaults={RSS_DEFAULTS} summary={rssSummary} />;
}

export function NotificationsConfig() {
  return (
    <>
      <FlatSectionForm section="misc" title="Email" specs={EMAIL_SPECS} />
      {NOTIFIER_SECTIONS.map((notifier) => (
        <FlatSectionForm key={notifier.section} section={notifier.section} title={notifier.title} prefix={`${notifier.section}_`} />
      ))}
    </>
  );
}

export const CONFIG_SECTIONS = {
  general: { label: "General", component: GeneralConfig },
  servers: { label: "Servers", component: ServersSection },
  categories: { label: "Categories", component: CategoriesConfig },
  rss: { label: "RSS", component: RssConfig },
  scheduling: { label: "Scheduling", component: ScheduleSection },
  notifications: { label: "Notifications", component: NotificationsConfig },
} as const;

export type ConfigSectionId = keyof typeof CONFIG_SECTIONS;

export const CONFIG_SECTION_IDS: readonly ConfigSectionId[] = ["general", "servers", "categories", "rss", "scheduling", "notifications"];

export function isConfigSection(value: string): value is ConfigSectionId {
  return Object.hasOwn(CONFIG_SECTIONS, value);
}
