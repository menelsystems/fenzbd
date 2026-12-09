import { useId } from "react";
import type { KeyboardEvent, ReactNode } from "react";

export type MenuItem =
  | { kind: "heading"; label: string }
  | { kind: "item"; label: string; onSelect: () => void; checked?: boolean; danger?: boolean };

type MenuProps = {
  label: string;
  trigger: ReactNode;
  items: MenuItem[];
  triggerClassName: string;
  align?: "start" | "end";
};

function focusSibling(event: KeyboardEvent<HTMLDivElement>, step: number): void {
  const items = [...event.currentTarget.querySelectorAll<HTMLButtonElement>("[role^=menuitem]")];
  if (items.length === 0) {
    return;
  }
  const index = items.indexOf(document.activeElement as HTMLButtonElement);
  const next = items.at((index + step) % items.length) ?? items[0];
  next?.focus();
  event.preventDefault();
}

function onMenuKeyDown(event: KeyboardEvent<HTMLDivElement>): void {
  if (event.key === "ArrowDown") {
    focusSibling(event, 1);
  } else if (event.key === "ArrowUp") {
    focusSibling(event, -1);
  }
}

function focusFirst(event: { currentTarget: HTMLDivElement; newState?: string }): void {
  if (event.newState === "open") {
    event.currentTarget.querySelector<HTMLButtonElement>("[role^=menuitem]")?.focus();
  }
}

/**
 * Popover menu on the native Popover API: light dismiss, Escape and top-layer stacking come
 * from the browser; CSS anchor positioning places it under its trigger.
 */
export function Menu({ label, trigger, items, triggerClassName, align = "start" }: MenuProps) {
  const id = useId();
  const anchor = `--menu-${id.replaceAll(":", "")}`;
  return (
    <>
      <button
        type="button"
        popoverTarget={id}
        aria-haspopup="menu"
        aria-label={label}
        className={triggerClassName}
        style={{ anchorName: anchor }}
      >
        {trigger}
      </button>
      <div
        id={id}
        popover="auto"
        role="menu"
        aria-label={label}
        tabIndex={-1}
        onKeyDown={onMenuKeyDown}
        onToggle={focusFirst}
        className="menu m-0 min-w-44 flex-col rounded-lg border border-line-strong bg-raised p-1 text-[13px] text-fg shadow-xl shadow-black/40 open:flex"
        style={{ positionAnchor: anchor, positionArea: align === "end" ? "bottom span-left" : "bottom span-right" }}
      >
        {items.map((item) =>
          item.kind === "heading" ? (
            <div
              key={`h-${item.label}`}
              role="presentation"
              className="px-2.5 pt-2 pb-1 text-[11px] font-medium tracking-[.08em] text-muted uppercase"
            >
              {item.label}
            </div>
          ) : (
            <button
              key={`i-${item.label}`}
              type="button"
              role={item.checked === undefined ? "menuitem" : "menuitemradio"}
              aria-checked={item.checked}
              popoverTarget={id}
              popoverTargetAction="hide"
              onClick={() => {
                item.onSelect();
              }}
              className={`flex h-8 cursor-pointer items-center gap-2 rounded-md px-2.5 text-left hover:bg-hover focus-visible:bg-hover ${item.danger === true ? "text-bad" : ""}`}
            >
              <span className="w-3 text-primary" aria-hidden="true">
                {item.checked === true ? "•" : ""}
              </span>
              {item.label}
            </button>
          ),
        )}
      </div>
    </>
  );
}
