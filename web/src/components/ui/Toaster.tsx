import { Toast } from "@base-ui/react/toast";
import { CloseIcon } from "./icons";
import { toastManager } from "~/lib/toast-store";

function Toasts() {
  const { toasts } = Toast.useToastManager();
  return toasts.map((item) => (
    <Toast.Root
      key={item.id}
      toast={item}
      className={`flex items-start gap-3 data-limited:hidden rounded-lg border bg-raised px-3.5 py-2.5 text-body shadow-lg shadow-black/40 ${item.type === "error" ? "border-missing/60 text-bad" : "border-line-strong text-fg"}`}
    >
      <Toast.Description className="m-0 min-w-0 flex-1 break-words" />
      <Toast.Close
        aria-label="Dismiss"
        className="-m-1.5 grid size-6 cursor-pointer place-items-center rounded text-muted hover:text-fg"
      >
        <CloseIcon size={12} />
      </Toast.Close>
    </Toast.Root>
  ));
}

export function Toaster() {
  return (
    <Toast.Provider toastManager={toastManager} limit={4}>
      <Toast.Portal>
        <Toast.Viewport className="fixed right-4 bottom-4 z-50 flex w-[min(380px,calc(100vw-32px))] flex-col-reverse gap-2">
          <Toasts />
        </Toast.Viewport>
      </Toast.Portal>
    </Toast.Provider>
  );
}
