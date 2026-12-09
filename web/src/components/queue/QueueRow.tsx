import { useState } from "react";
import type { DragEvent, KeyboardEvent } from "react";
import { DeleteJobsDialog } from "./DeleteJobsDialog";
import { JobDrawer } from "./JobDrawer";
import { JobMenu } from "./JobMenu";
import { RenameDialog } from "./RenameDialog";
import { isPaused, priorityLabel, slotProgress } from "./queue-model";
import { useJobAction } from "~/api/mutations";
import type { QueueSlot } from "~/api/types";
import { Button } from "~/components/ui/Button";
import { GripIcon, PauseIcon, PlayIcon } from "~/components/ui/icons";
import { ProgressBar } from "~/components/ui/ProgressBar";
import { categoryLabel, formatDuration, parseTimeLeft } from "~/lib/format";

export type DropMark = "before" | "after" | null;

export type RowDrag = {
  mark: DropMark;
  dragging: boolean;
  onDragStart: (id: string) => void;
  onDragOver: (id: string, after: boolean) => void;
  onDrop: () => void;
  onDragEnd: () => void;
  onStep: (id: string, step: -1 | 1) => void;
};

type QueueRowProps = {
  slot: QueueSlot;
  lastIndex: number;
  selected: boolean;
  onToggle: (id: string, on: boolean) => void;
  drag: RowDrag;
};

const ARROW_STEP: Partial<Record<string, -1 | 1>> = { ArrowUp: -1, ArrowDown: 1 };

type Panel = "details" | "rename" | "delete" | null;

const MARK_CLASS = {
  before: "shadow-[inset_0_2px_0_var(--color-primary)]",
  after: "shadow-[inset_0_-2px_0_var(--color-primary)]",
} as const;

function statusClass(slot: QueueSlot): string {
  if (slot.status === "Downloading") {
    return "text-primary";
  }
  return isPaused(slot) ? "text-backup" : "text-muted";
}

export function QueueRow({ slot, lastIndex, selected, onToggle, drag }: QueueRowProps) {
  const [panel, setPanel] = useState<Panel>(null);
  const action = useJobAction();
  const id = slot.nzo_id;
  const paused = isPaused(slot);
  const priority = priorityLabel(slot);
  const left = parseTimeLeft(slot.timeleft);
  const close = () => {
    setPanel(null);
  };

  const onGripKey = (event: KeyboardEvent<HTMLButtonElement>) => {
    const step = ARROW_STEP[event.key];
    if (step === undefined) {
      return;
    }
    event.preventDefault();
    const grip = event.currentTarget;
    drag.onStep(id, step);
    requestAnimationFrame(() => {
      grip.focus();
    });
  };
  const onDragOver = (event: DragEvent<HTMLLIElement>) => {
    if (!event.dataTransfer.types.includes("text/x-fenzbd-job")) {
      return;
    }
    event.preventDefault();
    const rect = event.currentTarget.getBoundingClientRect();
    drag.onDragOver(id, event.clientY > rect.top + rect.height / 2);
  };

  return (
    // Pointer drag-and-drop is an enhancement on the row; the grip button offers the same
    // reordering from the keyboard (ArrowUp / ArrowDown).
    // oxlint-disable-next-line jsx-a11y/no-noninteractive-element-interactions
    <li
      draggable
      onDragStart={(event) => {
        event.dataTransfer.effectAllowed = "move";
        event.dataTransfer.setData("text/x-fenzbd-job", id);
        drag.onDragStart(id);
      }}
      onDragOver={onDragOver}
      onDrop={(event) => {
        event.preventDefault();
        drag.onDrop();
      }}
      onDragEnd={() => {
        drag.onDragEnd();
      }}
      className={`grid grid-cols-[auto_auto_minmax(0,1fr)_auto] items-center gap-x-3 gap-y-2 border-b border-line px-3 py-3 last:border-b-0 sm:grid-cols-[auto_auto_minmax(0,1fr)_minmax(180px,260px)_auto] ${selected ? "bg-raised" : ""} ${drag.dragging ? "opacity-40" : ""} ${drag.mark ? MARK_CLASS[drag.mark] : ""}`}
    >
      <input
        type="checkbox"
        aria-label={`Select ${slot.filename}`}
        checked={selected}
        onChange={(event) => {
          onToggle(id, event.currentTarget.checked);
        }}
        className="size-4 accent-primary"
      />
      <button
        type="button"
        aria-label={`Reorder ${slot.filename}: arrow keys`}
        aria-keyshortcuts="ArrowUp ArrowDown"
        onKeyDown={onGripKey}
        className="grid size-7 cursor-grab place-items-center rounded text-muted hover:text-fg"
      >
        <GripIcon />
      </button>
      <div className="flex min-w-0 flex-col gap-1">
        <button
          type="button"
          onClick={() => {
            setPanel("details");
          }}
          className="mono cursor-pointer truncate text-left text-[13px] text-fg hover:underline"
          title={slot.filename}
        >
          {slot.filename}
        </button>
        <div className="flex flex-wrap gap-x-3 gap-y-0.5 text-[12px] text-muted">
          <span className={statusClass(slot)}>{slot.status}</span>
          <span>{categoryLabel(slot.cat)}</span>
          {priority === "Normal" ? null : <span className="text-backup">{priority}</span>}
          {slot.labels.map((label) => (
            <span key={label} className="text-bad">
              {label}
            </span>
          ))}
        </div>
      </div>
      <div className="col-span-4 col-start-1 flex flex-col gap-1.5 sm:col-span-1 sm:col-start-auto">
        <ProgressBar
          value={slotProgress(slot)}
          label={`${slot.filename} progress`}
          color={paused ? "var(--color-backup)" : "var(--color-primary)"}
        />
        <div className="mono flex justify-between gap-2 text-[11.5px] text-muted">
          <span>
            {slot.size} · {slot.sizeleft} left
          </span>
          <span>
            {slot.percentage}%{left > 0 ? ` · ${formatDuration(left)}` : ""}
          </span>
        </div>
      </div>
      <div className="col-start-4 row-start-1 flex items-center gap-1 sm:col-start-auto sm:row-start-auto">
        <Button
          variant="ghost"
          size="sm"
          className="w-8 px-0"
          aria-label={paused ? `Resume ${slot.filename}` : `Pause ${slot.filename}`}
          onClick={() => {
            action.mutate({ kind: paused ? "resume" : "pause", ids: [id] });
          }}
        >
          {paused ? <PlayIcon /> : <PauseIcon />}
        </Button>
        <JobMenu
          slot={slot}
          lastIndex={lastIndex}
          onRename={() => {
            setPanel("rename");
          }}
          onDelete={() => {
            setPanel("delete");
          }}
        />
      </div>
      {panel === "details" ? <JobDrawer slot={slot} onClose={close} /> : null}
      {panel === "rename" ? (
        <RenameDialog
          name={slot.filename}
          onClose={close}
          onRename={(name) => {
            action.mutate({ kind: "rename", ids: [id], name });
          }}
        />
      ) : null}
      {panel === "delete" ? (
        <DeleteJobsDialog
          names={[slot.filename]}
          onClose={close}
          onConfirm={(deleteFiles) => {
            action.mutate({ kind: "delete", ids: [id], deleteFiles });
          }}
        />
      ) : null}
    </li>
  );
}
