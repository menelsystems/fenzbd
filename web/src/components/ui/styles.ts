export const inputClass =
  "h-9 w-full min-w-0 rounded-md border border-line-strong bg-ground px-3 text-body text-fg placeholder:text-muted/70";

export const labelClass = "text-meta font-medium text-dim";

/** Fades and scales a popup in from its anchor, and softer out. */
export const popupMotion =
  "origin-(--transform-origin) transition-[opacity,scale] duration-150 ease-out data-starting-style:scale-[0.96] data-starting-style:opacity-0 data-ending-style:scale-[0.98] data-ending-style:opacity-0";

/** 10px outside the 6px options and 4px padding, so the corners stay concentric. */
export const popupClass = `max-h-(--available-height) min-w-(--anchor-width) overflow-y-auto rounded-[10px] border border-line-strong bg-raised p-1 text-body text-fg shadow-xl shadow-black/40 outline-none ${popupMotion}`;

export const optionClass =
  "flex h-8 cursor-pointer items-center gap-2 rounded-md px-2.5 outline-none select-none data-highlighted:bg-hover";
