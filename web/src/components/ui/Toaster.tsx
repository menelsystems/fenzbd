import { useSyncExternalStore } from "react";
import { CloseIcon } from "./icons";
import { dismissToast, getToasts, subscribeToasts } from "~/lib/toast-store";

export function Toaster() {
  const toasts = useSyncExternalStore(subscribeToasts, getToasts, getToasts);
  return (
    <section
      aria-label="Notifications"
      aria-live="polite"
      className="fixed right-4 bottom-4 z-50 flex w-[min(380px,calc(100vw-32px))] flex-col gap-2"
    >
      {toasts.map((item) => (
        <div
          key={item.id}
          role={item.tone === "error" ? "alert" : "status"}
          className={`flex items-start gap-3 rounded-lg border bg-raised px-3.5 py-2.5 text-[13px] shadow-lg shadow-black/40 ${item.tone === "error" ? "border-missing/60 text-bad" : "border-line-strong text-fg"}`}
        >
          <span className="min-w-0 flex-1 break-words">{item.message}</span>
          <button
            type="button"
            aria-label="Dismiss"
            onClick={() => {
              dismissToast(item.id);
            }}
            className="cursor-pointer text-muted hover:text-fg"
          >
            <CloseIcon size={12} />
          </button>
        </div>
      ))}
    </section>
  );
}
