import { Toolbar } from "@base-ui/react/toolbar";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { DeleteJobsDialog } from "./DeleteJobsDialog";
import { useJobAction } from "~/api/mutations";
import { catsQuery } from "~/api/queries";
import type { QueueSlot } from "~/api/types";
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
    <Toolbar.Root
      aria-label="Selected jobs"
      className="flex flex-wrap items-center gap-2 rounded-lg border border-line-strong bg-raised px-3 py-2"
    >
      <span className="mono mr-2 text-[12.5px]">{selected.length} selected</span>
      <Toolbar.Button
        className={buttonClass("default", "sm")}
        onClick={() => {
          action.mutate({ kind: "pause", ids });
        }}
      >
        Pause
      </Toolbar.Button>
      <Toolbar.Button
        className={buttonClass("default", "sm")}
        onClick={() => {
          action.mutate({ kind: "resume", ids });
        }}
      >
        Resume
      </Toolbar.Button>
      <Menu
        label="Priority"
        triggerClassName={menuTrigger}
        inToolbar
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
        inToolbar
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
      <Toolbar.Button
        className={buttonClass("danger", "sm")}
        onClick={() => {
          setConfirming(true);
        }}
      >
        Delete
      </Toolbar.Button>
      <span className="flex-1" />
      <Toolbar.Button className={buttonClass("ghost", "sm")} onClick={onClear}>
        Clear
      </Toolbar.Button>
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
    </Toolbar.Root>
  );
}
