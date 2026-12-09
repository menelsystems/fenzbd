import { CategoriesConfig, GeneralConfig, NotificationsConfig, RssConfig } from "./ConfigSections";
import { ScheduleSection } from "./ScheduleSection";
import { ServersSection } from "~/components/servers/ServersSection";

export const CONFIG_SECTIONS = {
  general: { label: "General", component: GeneralConfig },
  servers: { label: "Servers", component: ServersSection },
  categories: { label: "Categories", component: CategoriesConfig },
  rss: { label: "RSS", component: RssConfig },
  scheduling: { label: "Scheduling", component: ScheduleSection },
  notifications: { label: "Notifications", component: NotificationsConfig },
} as const;

export type ConfigSectionId = keyof typeof CONFIG_SECTIONS;

export const CONFIG_SECTION_IDS: readonly ConfigSectionId[] = [
  "general",
  "servers",
  "categories",
  "rss",
  "scheduling",
  "notifications",
];

export function isConfigSection(value: string): value is ConfigSectionId {
  return Object.hasOwn(CONFIG_SECTIONS, value);
}
