import { useState } from "react";
import { dropIndex, stepIndex } from "./queue-model";
import { QueueRow } from "./QueueRow";
import type { DropMark, RowDrag } from "./QueueRow";
import { useJobAction } from "~/api/mutations";
import type { QueueSlot } from "~/api/types";

type QueueListProps = {
  slots: QueueSlot[];
  lastIndex: number;
  selected: ReadonlySet<string>;
  onToggle: (id: string, on: boolean) => void;
  onAnnounce: (message: string) => void;
};

type DragState = { id: string; overId: string | null; after: boolean };

function dropMark(drag: DragState | null, id: string): DropMark {
  if (!drag || drag.overId !== id || drag.id === id) {
    return null;
  }
  return drag.after ? "after" : "before";
}

export function QueueList({ slots, lastIndex, selected, onToggle, onAnnounce }: QueueListProps) {
  const [drag, setDrag] = useState<DragState | null>(null);
  const action = useJobAction();

  const move = (id: string, to: number) => {
    action.mutate({ kind: "move", ids: [id], to });
    const name = slots.find((slot) => slot.nzo_id === id)?.filename ?? "Job";
    onAnnounce(`${name} moved to position ${to + 1}`);
  };

  const rowDrag = (slot: QueueSlot): RowDrag => ({
    mark: dropMark(drag, slot.nzo_id),
    dragging: drag?.id === slot.nzo_id,
    onDragStart: (id) => {
      setDrag({ id, overId: null, after: false });
    },
    onDragOver: (overId, after) => {
      setDrag((current) =>
        current && (current.overId !== overId || current.after !== after) ? { ...current, overId, after } : current,
      );
    },
    onDrop: () => {
      if (drag?.overId) {
        const to = dropIndex(slots, drag.id, drag.overId, drag.after);
        if (to !== null) {
          move(drag.id, to);
        }
      }
      setDrag(null);
    },
    onDragEnd: () => {
      setDrag(null);
    },
    onStep: (id, step) => {
      const to = stepIndex(slots, id, step);
      if (to !== null) {
        move(id, to);
      }
    },
  });

  return (
    <ul aria-label="Queue" className="panel m-0 list-none overflow-hidden p-0">
      {slots.map((slot) => (
        <QueueRow
          key={slot.nzo_id}
          slot={slot}
          lastIndex={lastIndex}
          selected={selected.has(slot.nzo_id)}
          onToggle={onToggle}
          drag={rowDrag(slot)}
        />
      ))}
    </ul>
  );
}
