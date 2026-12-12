import { Dialog as Base } from "@base-ui/react/dialog";
import type { ReactNode } from "react";
import { CloseIcon } from "./icons";

type DialogProps = {
  title: string;
  onClose: () => void;
  children: ReactNode;
  footer?: ReactNode;
  wide?: boolean;
  /** Renders as a right-hand drawer instead of a centred dialog. */
  drawer?: boolean;
};

/**
 * Modal dialog. Mount it to open it; any dismissal (Escape, the backdrop, the close button)
 * calls `onClose`, which unmounts it. Focus returns to whatever had it before.
 */
export function Dialog({ title, onClose, children, footer, wide = false, drawer = false }: DialogProps) {
  const shape = drawer
    ? "top-0 right-0 h-dvh w-[min(720px,100vw)] border-y-0 border-r-0"
    : `top-1/2 left-1/2 max-h-[calc(100dvh-32px)] -translate-1/2 rounded-[10px] ${wide ? "w-[min(760px,calc(100vw-32px))]" : "w-[min(480px,calc(100vw-32px))]"}`;
  return (
    <Base.Root
      open
      onOpenChange={(open) => {
        if (!open) {
          onClose();
        }
      }}
    >
      <Base.Portal>
        <Base.Backdrop className="fixed inset-0 bg-black/60" />
        <Base.Popup className={`fixed flex flex-col border border-line bg-surface text-fg ${shape}`}>
          <div className="flex items-center gap-3 border-b border-line px-5 py-4">
            <Base.Title className="m-0 min-w-0 flex-1 truncate text-[15px] font-medium">{title}</Base.Title>
            <Base.Close
              aria-label="Close"
              className="grid size-8 cursor-pointer place-items-center rounded-md text-muted hover:bg-hover hover:text-fg"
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
