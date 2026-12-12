import { useId } from "react";
import type { ReactNode } from "react";
import { createPortal } from "react-dom";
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
 * Opens the dialog on mount. On unmount (any close path: Cancel, Save, Escape) it is closed
 * while still attached, so the browser returns focus to the element that opened it.
 */
function openModal(node: HTMLDialogElement | null): (() => void) | undefined {
  if (!node || typeof node.showModal !== "function") {
    return undefined;
  }
  if (!node.open) {
    node.showModal();
  }
  return () => {
    if (node.open) {
      node.close();
    }
  };
}

/**
 * Native modal `<dialog>`: focus trapping, Escape and the backdrop come from the browser.
 * Mount it to open it; unmount it (via `onClose`) to close it.
 *
 * StrictMode detaches and reattaches refs once on mount, so `openModal` closes and reopens the
 * dialog. The browser queues that `close` event, which arrives after the dialog is open again:
 * only a close that leaves the dialog closed counts.
 */
export function Dialog({ title, onClose, children, footer, wide = false, drawer = false }: DialogProps) {
  const titleId = useId();
  const shape = drawer
    ? "m-0 ml-auto h-dvh max-h-dvh w-[min(720px,100vw)] max-w-none rounded-none border-y-0 border-r-0"
    : `m-auto max-h-[calc(100dvh-32px)] rounded-[10px] ${wide ? "w-[min(760px,calc(100vw-32px))]" : "w-[min(480px,calc(100vw-32px))]"}`;
  if (typeof document === "undefined") {
    return null;
  }
  // Portalled so a dialog opened from a list row is not a descendant of that (draggable) row.
  return createPortal(
    <dialog
      ref={openModal}
      aria-labelledby={titleId}
      onClose={(event) => {
        if (!event.currentTarget.open) {
          onClose();
        }
      }}
      className={`flex-col border border-line bg-surface p-0 text-fg backdrop:bg-black/60 open:flex ${shape}`}
    >
      <div className="flex items-center gap-3 border-b border-line px-5 py-4">
        <h2 id={titleId} className="min-w-0 flex-1 truncate text-[15px] font-medium">
          {title}
        </h2>
        <form method="dialog">
          <button
            type="submit"
            aria-label="Close"
            className="grid size-8 cursor-pointer place-items-center rounded-md text-muted hover:bg-hover hover:text-fg"
          >
            <CloseIcon />
          </button>
        </form>
      </div>
      <div className="min-h-0 flex-1 overflow-auto px-5 py-4">{children}</div>
      {footer ? <div className="flex flex-wrap justify-end gap-2 border-t border-line px-5 py-3">{footer}</div> : null}
    </dialog>,
    document.body,
  );
}
