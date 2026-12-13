import { Dialog as Base } from "@base-ui/react/dialog";
import { useRef } from "react";
import type { ReactNode } from "react";
import { CloseIcon } from "./icons";
import { playDismiss } from "~/lib/sound";

type DialogProps = {
  title: string;
  onClose: () => void;
  children: ReactNode;
  footer?: ReactNode;
  wide?: boolean;
  /** Renders as a right-hand drawer instead of a centred dialog. */
  drawer?: boolean;
};

const FIELD = "input:not([type=hidden]):not([type=file]), textarea";

/**
 * Modal dialog. Mount it to open it; any dismissal (Escape, the backdrop, the close button)
 * calls `onClose`, which unmounts it. Focus starts in the first text field, if any, and returns to
 * whatever had it before.
 */

export function Dialog({ title, onClose, children, footer, wide = false, drawer = false }: DialogProps) {
  const popup = useRef<HTMLDivElement>(null);
  const shape = drawer
    ? "top-0 right-0 h-dvh w-[min(720px,100vw)] border-y-0 border-r-0 transition-[opacity,translate] duration-200 ease-out starting:translate-x-6 starting:opacity-0"
    : `top-1/2 left-1/2 max-h-[calc(100dvh-32px)] -translate-1/2 rounded-[10px] transition-[opacity,scale] duration-150 ease-out starting:scale-[0.96] starting:opacity-0 ${wide ? "w-[min(760px,calc(100vw-32px))]" : "w-[min(480px,calc(100vw-32px))]"}`;
  return (
    <Base.Root
      open
      onOpenChange={(open, details) => {
        playDismiss(open, details.reason);
        if (!open) {
          onClose();
        }
      }}
    >
      <Base.Portal>
        <Base.Backdrop className="fixed inset-0 bg-black/60 transition-opacity duration-150 ease-out starting:opacity-0" />
        <Base.Popup
          ref={popup}
          // A form dialog starts in its first field; others on their first control.
          initialFocus={() => popup.current?.querySelector<HTMLElement>(FIELD) ?? true}
          className={`fixed flex flex-col border border-line bg-surface text-fg ${shape}`}
        >
          <div className="flex items-center gap-3 border-b border-line px-5 py-4">
            <Base.Title className="m-0 min-w-0 flex-1 truncate text-title font-medium">{title}</Base.Title>
            <Base.Close
              aria-label="Close"
              data-cuelume-close=""
              className="relative -mr-2 grid size-8 cursor-pointer place-items-center rounded-md text-muted transition-colors after:absolute after:-inset-1 after:content-[''] hover:bg-hover hover:text-fg"
            >
              <CloseIcon />
            </Base.Close>
          </div>
          <div className="min-h-0 flex-1 overflow-auto px-5 py-4">{children}</div>
          {footer ? (
            <div className="flex flex-wrap justify-end gap-2 border-t border-line px-5 py-3">{footer}</div>
          ) : null}
        </Base.Popup>
      </Base.Portal>
    </Base.Root>
  );
}
