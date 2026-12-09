import { useQuery } from "@tanstack/react-query";
import { useJobAction } from "~/api/mutations";
import type { JobAction } from "~/api/mutations";
import { catsQuery } from "~/api/queries";
import type { QueueSlot } from "~/api/types";
import { buttonClass } from "~/components/ui/button-class";
import { MoreIcon } from "~/components/ui/icons";
import { Menu } from "~/components/ui/Menu";
import type { MenuItem } from "~/components/ui/Menu";
import { categoryLabel } from "~/lib/format";
import { JOB_PP, JOB_PRIORITIES } from "~/lib/options";
import { useQueueContext } from "./queue-context";
import { priorityLabel } from "./queue-model";

export function JobMenu({ slot }: { slot: QueueSlot }) {
  const { lastIndex, openPanel } = useQueueContext();
  const { data: cats = [] } = useQuery(catsQuery);
  const action = useJobAction();
  const id = slot.nzo_id;
  const run = (next: JobAction) => () => {
    action.mutate(next);
  };
  const items: MenuItem[] = [
    { kind: "item", label: "Move to top", onSelect: run({ kind: "move", ids: [id], to: 0 }) },
    { kind: "item", label: "Move to bottom", onSelect: run({ kind: "move", ids: [id], to: lastIndex }) },
    { kind: "heading", label: "Priority" },
    ...JOB_PRIORITIES.map((option) => ({
      kind: "item" as const,
      label: option.label,
      checked: priorityLabel(slot) === option.label,
      onSelect: run({ kind: "priority", ids: [id], priority: option.value }),
    })),
    { kind: "heading", label: "Category" },
    ...cats.map((cat) => ({
      kind: "item" as const,
      label: categoryLabel(cat),
      checked: categoryLabel(slot.cat) === categoryLabel(cat),
      onSelect: run({ kind: "category", ids: [id], category: cat }),
    })),
    { kind: "heading", label: "Post-processing" },
    ...JOB_PP.map((option) => ({
      kind: "item" as const,
      label: option.label,
      checked: slot.unpackopts === String(option.value),
      onSelect: run({ kind: "pp", ids: [id], pp: option.value }),
    })),
    { kind: "heading", label: "Job" },
    {
      kind: "item",
      label: "Rename…",
      onSelect: () => {
        openPanel("rename", slot);
      },
    },
    {
      kind: "item",
      label: "Delete…",
      danger: true,
      onSelect: () => {
        openPanel("delete", slot);
      },
    },
  ];
  return (
    <Menu
      label={`Actions for ${slot.filename}`}
      align="end"
      items={items}
      trigger={<MoreIcon />}
      triggerClassName={`${buttonClass("ghost", "sm")} w-8 px-0`}
    />
  );
}
