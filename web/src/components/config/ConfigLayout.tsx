import { Link, Outlet } from "@tanstack/react-router";
import { CONFIG_SECTIONS, CONFIG_SECTION_IDS } from "./registry";

const SECTIONS = CONFIG_SECTION_IDS.map((id) => ({ id, label: CONFIG_SECTIONS[id].label }));

export function ConfigLayout() {
  return (
    <div className="flex flex-col gap-6 md:flex-row md:items-start">
      <nav
        aria-label="Config"
        className="flex shrink-0 flex-row flex-wrap gap-1 text-body md:sticky md:top-4 md:w-44 md:flex-col"
      >
        <h1 className="heading m-0 mb-2 w-full px-3">Config</h1>
        {SECTIONS.map((section) => (
          <Link
            key={section.id}
            to="/config/$section"
            params={{ section: section.id }}
            data-cuelume-navigate=""
            className="rounded-md px-3 py-2 text-muted hover:text-fg"
            activeProps={{ className: "bg-raised text-fg", "aria-current": "page" }}
          >
            {section.label}
          </Link>
        ))}
      </nav>
      <div className="flex min-w-0 flex-1 flex-col gap-6">
        <Outlet />
      </div>
    </div>
  );
}
