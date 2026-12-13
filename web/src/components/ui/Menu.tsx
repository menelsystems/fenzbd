import { Toolbar } from "@base-ui/react/toolbar";
import { Menu as Base } from "@base-ui/react/menu";
import type { ReactNode } from "react";
import { popupMotion } from "./styles";
import { playDismiss } from "~/lib/sound";

export type MenuItem =
  | { kind: "heading"; label: string }
  | { kind: "item"; label: string; onSelect: () => void; checked?: boolean; danger?: boolean };

type Entry = Extract<MenuItem, { kind: "item" }>;
type Section = { heading: string | undefined; entries: Entry[] };

type MenuProps = {
  label: string;
  trigger: ReactNode;
  items: MenuItem[];
  triggerClassName: string;
  align?: "start" | "end";
  /** Set when the menu sits in a Base UI `Toolbar`, so the trigger joins its arrow-key focus. */
  inToolbar?: boolean;
};

/** Splits the flat item list at each heading. */
function sections(items: MenuItem[]): Section[] {
  const out: Section[] = [];
  for (const item of items) {
    if (item.kind === "heading") {
      out.push({ heading: item.label, entries: [] });
    } else {
      const last = out.at(-1);
      if (last) {
        last.entries.push(item);
      } else {
        out.push({ heading: undefined, entries: [item] });
      }
    }
  }
  return out;
}

const itemClass =
  "flex h-8 cursor-pointer items-center gap-2 rounded-md px-2.5 text-left outline-none select-none data-highlighted:bg-hover";

function itemTone(entry: Entry): string {
  return entry.danger === true ? `${itemClass} text-bad` : itemClass;
}

function ActionItem({ entry }: { entry: Entry }) {
  return (
    <Base.Item
      data-cuelume-select=""
      onClick={() => {
        entry.onSelect();
      }}
      className={itemTone(entry)}
    >
      <span className="w-3" aria-hidden="true" />
      {entry.label}
    </Base.Item>
  );
}

/** Items with `checked` in a section form one choice; items without it stay plain actions. */
function SectionItems({ entries }: { entries: Entry[] }) {
  if (entries.some((entry) => entry.checked !== undefined)) {
    const current = entries.findIndex((entry) => entry.checked === true);
    return (
      <Base.RadioGroup
        value={current === -1 ? null : current}
        onValueChange={(value: number) => {
          entries[value]?.onSelect();
        }}
      >
        {entries.map((entry, index) =>
          entry.checked === undefined ? (
            <ActionItem key={entry.label} entry={entry} />
          ) : (
            <Base.RadioItem
              key={entry.label}
              value={index}
              closeOnClick
              data-cuelume-select=""
              className={itemTone(entry)}
            >
              <span className="w-3 text-primary" aria-hidden="true">
                <Base.RadioItemIndicator>•</Base.RadioItemIndicator>
              </span>
              {entry.label}
            </Base.RadioItem>
          ),
        )}
      </Base.RadioGroup>
    );
  }
  return entries.map((entry) => <ActionItem key={entry.label} entry={entry} />);
}

export function Menu({ label, trigger, items, triggerClassName, align = "start", inToolbar = false }: MenuProps) {
  const button = (
    <Base.Trigger aria-label={label} data-cuelume-open="" data-cuelume-emphasis="subtle" className={triggerClassName}>
      {trigger}
    </Base.Trigger>
  );
  return (
    <Base.Root
      modal={false}
      onOpenChange={(open, details) => {
        playDismiss(open, details.reason, "subtle");
      }}
    >
      {inToolbar ? <Toolbar.Button render={button} /> : button}
      <Base.Portal>
        <Base.Positioner align={align} sideOffset={4} className="z-50 outline-none">
          <Base.Popup
            aria-label={label}
            className={`flex max-h-(--available-height) min-w-44 flex-col overflow-y-auto rounded-[10px] border border-line-strong bg-raised p-1 text-body text-fg shadow-xl shadow-black/40 outline-none ${popupMotion}`}
          >
            {sections(items).map((section) => (
              <Base.Group key={section.heading ?? ""}>
                {section.heading === undefined ? null : (
                  <Base.GroupLabel className="px-2.5 pt-2 pb-1 text-caption font-medium tracking-[.08em] text-muted uppercase">
                    {section.heading}
                  </Base.GroupLabel>
                )}
                <SectionItems entries={section.entries} />
              </Base.Group>
            ))}
          </Base.Popup>
        </Base.Positioner>
      </Base.Portal>
    </Base.Root>
  );
}
