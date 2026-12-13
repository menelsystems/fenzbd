import { Toast } from "@base-ui/react/toast";
import { play } from "cuelume";

export type ToastTone = "info" | "error";

const DISMISS_MS = { info: 3000, error: 7000 } as const;

/** One queue for the whole app, so code outside React (mutations, the router) can toast. */
export const toastManager = Toast.createToastManager();

export function toast(message: string, tone: ToastTone = "info"): void {
  // Toasts report outcomes of the user's own actions: added, saved, copied, or failed.
  play(tone === "error" ? "error" : "success", { emphasis: "subtle" });
  toastManager.add({
    description: message,
    type: tone,
    timeout: DISMISS_MS[tone],
    priority: tone === "error" ? "high" : "low",
  });
}

export function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
