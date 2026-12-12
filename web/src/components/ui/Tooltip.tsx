import { Tooltip as Base } from "@base-ui/react/tooltip";
import type { ReactElement } from "react";

export const TooltipProvider = Base.Provider;

type TooltipProps = { label: string; children: ReactElement<Record<string, unknown>> };

/** Shows `label` on hover or focus of `children` (one element, which receives the trigger props). */
export function Tooltip({ label, children }: TooltipProps) {
  return (
    <Base.Root>
      <Base.Trigger render={children} />
      <Base.Portal>
        <Base.Positioner sideOffset={6} className="z-50">
          <Base.Popup className="mono max-w-[min(560px,calc(100vw-32px))] rounded-md border border-line-strong bg-raised px-2.5 py-1.5 text-[12px] [overflow-wrap:anywhere] text-fg shadow-lg shadow-black/40">
            {label}
          </Base.Popup>
        </Base.Positioner>
      </Base.Portal>
    </Base.Root>
  );
}
