import type { QueueSlot } from "~/api/types";

/** Absolute queue index for `mode=switch` when dropping `dragId` before/after `targetId`. */
export function dropIndex(
  slots: readonly QueueSlot[],
  dragId: string,
  targetId: string,
  after: boolean,
): number | null {
  const from = slots.findIndex((slot) => slot.nzo_id === dragId);
  const to = slots.findIndex((slot) => slot.nzo_id === targetId);
  const target = slots[to];
  if (from === -1 || target === undefined || from === to) {
    return null;
  }
  let position = to + (after ? 1 : 0);
  if (from < position) {
    position -= 1;
  }
  return position === from ? null : target.index - to + position;
}

/** Index after moving one step up (-1) or down (+1), or null at an edge. */
export function stepIndex(slots: readonly QueueSlot[], id: string, step: -1 | 1): number | null {
  const from = slots.findIndex((slot) => slot.nzo_id === id);
  const neighbour = slots[from + step];
  return from === -1 || neighbour === undefined ? null : neighbour.index;
}

export function slotProgress(slot: QueueSlot): number {
  return Math.min(1, Math.max(0, Number(slot.percentage) / 100));
}

export function priorityLabel(slot: QueueSlot): string {
  return typeof slot.priority === "string" ? slot.priority : "Normal";
}

export function isPaused(slot: QueueSlot): boolean {
  return slot.status === "Paused";
}
