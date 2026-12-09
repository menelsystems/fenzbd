import { createContext, use } from "react";
import type { QueueSlot } from "~/api/types";

export type PanelKind = "details" | "rename" | "delete";

export type QueueContextValue = {
  /** Absolute index of the last job, for "Move to bottom". */
  lastIndex: number;
  /** Opens a job dialog; it is owned by the page, so a poll that drops the row keeps it open. */
  openPanel: (kind: PanelKind, slot: QueueSlot) => void;
};

export const QueueContext = createContext<QueueContextValue>({
  lastIndex: 0,
  openPanel: () => {
    // No provider: rows rendered on their own (tests) open nothing.
  },
});

export function useQueueContext(): QueueContextValue {
  return use(QueueContext);
}
