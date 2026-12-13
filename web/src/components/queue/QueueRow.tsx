import { Tooltip } from "~/components/ui/Tooltip";
import { Button as BaseButton } from "@base-ui/react/button";
import { Checkbox } from "~/components/ui/Checkbox";
import type { DragEvent, KeyboardEvent } from "react";
import { JobMenu } from "./JobMenu";
import { useQueueContext } from "./queue-context";
import { PRIORITY_LABELS, STATE_LABELS, isPaused, jobProgress } from "./queue-model";
import { useJobAction } from "~/api/mutations";
import type { QueueJob } from "~/api/types";
import { Button } from "~/components/ui/Button";
import { GripIcon, PauseIcon, PlayIcon } from "~/components/ui/icons";
import { ProgressBar } from "~/components/ui/ProgressBar";
import { categoryLabel, formatBytes, formatDuration } from "~/lib/format";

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
  slot: QueueJob;
  selected: boolean;
  onToggle: (id: string, on: boolean) => void;
  drag: RowDrag;
};

const ARROW_STEP: Partial<Record<string, -1 | 1>> = { ArrowUp: -1, ArrowDown: 1 };

const MARK_CLASS = {
  before: "shadow-[inset_0_2px_0_var(--color-primary)]",
  after: "shadow-[inset_0_-2px_0_var(--color-primary)]",
} as const;

function statusClass(slot: QueueJob): string {
  if (slot.state === "downloading") {
    return "text-primary";
  }
  return isPaused(slot) ? "text-backup" : "text-muted";
}

export function QueueRow({ slot, selected, onToggle, drag }: QueueRowProps) {
  const { openPanel } = useQueueContext();
  const action = useJobAction();
  const { id } = slot;
  const paused = isPaused(slot);
  const percent = Math.floor(jobProgress(slot) * 100);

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
      <Checkbox
        aria-label={`Select ${slot.name}`}
        checked={selected}
        onCheckedChange={(checked) => {
          onToggle(id, checked);
        }}
      />
      <BaseButton
        aria-label={`Reorder ${slot.name}`}
        aria-keyshortcuts="ArrowUp ArrowDown"
        onKeyDown={onGripKey}
        className="grid size-7 cursor-grab place-items-center rounded text-muted hover:text-fg"
      >
        <GripIcon />
      </BaseButton>
      <div className="flex min-w-0 flex-col gap-1">
        <Tooltip label={slot.name}>
          <BaseButton
            onClick={() => {
              openPanel("details", slot);
            }}
            className="mono cursor-pointer truncate text-left text-body text-fg hover:underline"
          >
            {slot.name}
          </BaseButton>
        </Tooltip>
        <div className="flex flex-wrap gap-x-3 gap-y-0.5 text-meta text-muted">
          <span className={statusClass(slot)}>{STATE_LABELS[slot.state]}</span>
          <span>{categoryLabel(slot.category ?? "")}</span>
          {slot.priority === "normal" ? null : <span className="text-backup">{PRIORITY_LABELS[slot.priority]}</span>}
          {slot.labels.map((label) => (
            <span key={label} className="text-bad">
              {label}
            </span>
          ))}
        </div>
      </div>
      <div className="col-span-4 col-start-1 flex flex-col gap-1.5 sm:col-span-1 sm:col-start-auto">
        <ProgressBar
          value={jobProgress(slot)}
          label={`${slot.name} progress`}
          color={paused ? "var(--color-backup)" : "var(--color-primary)"}
        />
        <div className="mono flex justify-between gap-2 text-caption text-muted">
          <span>
            {formatBytes(slot.size_bytes)} · {formatBytes(slot.remaining_bytes)} left
          </span>
          <span>
            {percent}%{slot.eta_secs ? ` · ${formatDuration(slot.eta_secs)}` : ""}
          </span>
        </div>
      </div>
      <div className="col-start-4 row-start-1 flex items-center gap-1 sm:col-start-auto sm:row-start-auto">
        <Button
          variant="ghost"
          size="sm"
          cue="toggle"
          className="w-8 px-0"
          aria-label={paused ? `Resume ${slot.name}` : `Pause ${slot.name}`}
          onClick={() => {
            action.mutate({ kind: paused ? "resume" : "pause", ids: [id] });
          }}
        >
          {paused ? <PlayIcon /> : <PauseIcon />}
        </Button>
        <JobMenu slot={slot} />
      </div>
    </li>
  );
}
