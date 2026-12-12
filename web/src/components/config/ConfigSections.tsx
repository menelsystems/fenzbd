import { ApiKeyPanel } from "./ApiKeyPanel";
import { FlatSectionForm } from "./FlatSectionForm";
import { ListSection } from "./ListSection";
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
  return (
    <ListSection section="rss" title="RSS" noun="feed" specs={RSS_SPECS} defaults={RSS_DEFAULTS} summary={rssSummary} />
  );
}

export function NotificationsConfig() {
  return (
    <>
      <FlatSectionForm section="misc" title="Email" specs={EMAIL_SPECS} />
      {NOTIFIER_SECTIONS.map((notifier) => (
        <details key={notifier.section} className="panel group">
          <summary className="section-title flex cursor-pointer list-none items-center gap-2 px-5 py-4">
            <span className="transition-transform group-open:rotate-90" aria-hidden="true">
              ›
            </span>
            {notifier.title}
          </summary>
          <FlatSectionForm section={notifier.section} title={notifier.title} prefix={`${notifier.section}_`} bare />
        </details>
      ))}
    </>
  );
}
