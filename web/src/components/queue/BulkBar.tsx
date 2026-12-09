import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { DeleteJobsDialog } from "./DeleteJobsDialog";
import { useJobAction } from "~/api/mutations";
import { catsQuery } from "~/api/queries";
import type { QueueSlot } from "~/api/types";
import { Button } from "~/components/ui/Button";
import { buttonClass } from "~/components/ui/button-class";
import { ChevronIcon } from "~/components/ui/icons";
import { Menu } from "~/components/ui/Menu";
import { categoryLabel } from "~/lib/format";
import { JOB_PRIORITIES } from "~/lib/options";

type BulkBarProps = { selected: QueueSlot[]; onClear: () => void };

export function BulkBar({ selected, onClear }: BulkBarProps) {
  const { data: cats = [] } = useQuery(catsQuery);
  const action = useJobAction();
  const [confirming, setConfirming] = useState(false);
  const ids = selected.map((slot) => slot.nzo_id);
  const menuTrigger = buttonClass("default", "sm");
  return (
    <div
      role="toolbar"
      aria-label="Selected jobs"
      className="flex flex-wrap items-center gap-2 rounded-lg border border-line-strong bg-raised px-3 py-2"
    >
      <span className="mono mr-2 text-[12.5px]">{selected.length} selected</span>
      <Button
        size="sm"
        onClick={() => {
          action.mutate({ kind: "pause", ids });
        }}
      >
        Pause
      </Button>
      <Button
        size="sm"
        onClick={() => {
          action.mutate({ kind: "resume", ids });
        }}
      >
        Resume
      </Button>
      <Menu
        label="Priority"
        triggerClassName={menuTrigger}
        trigger={
          <>
            Priority <ChevronIcon />
          </>
        }
        items={JOB_PRIORITIES.map((option) => ({
          kind: "item",
          label: option.label,
          onSelect: () => {
            action.mutate({ kind: "priority", ids, priority: option.value });
          },
        }))}
      />
      <Menu
        label="Category"
        triggerClassName={menuTrigger}
        trigger={
          <>
            Category <ChevronIcon />
          </>
        }
        items={cats.map((cat) => ({
          kind: "item",
          label: categoryLabel(cat),
          onSelect: () => {
            action.mutate({ kind: "category", ids, category: cat });
          },
        }))}
      />
      <Button
        size="sm"
        variant="danger"
        onClick={() => {
          setConfirming(true);
        }}
      >
        Delete
      </Button>
      <span className="flex-1" />
      <Button size="sm" variant="ghost" onClick={onClear}>
        Clear
      </Button>
      {confirming ? (
        <DeleteJobsDialog
          names={selected.map((slot) => slot.filename)}
          onClose={() => {
            setConfirming(false);
          }}
          onConfirm={(deleteFiles) => {
            action.mutate({ kind: "delete", ids, deleteFiles });
            onClear();
          }}
        />
      ) : null}
    </div>
  );
}
