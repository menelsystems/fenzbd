import { DeleteJobsDialog } from "./DeleteJobsDialog";
import { JobDrawer } from "./JobDrawer";
import type { PanelKind } from "./queue-context";
import { RenameDialog } from "./RenameDialog";
import { useJobAction } from "~/api/mutations";
import type { QueueJob } from "~/api/types";

export type OpenPanel = { kind: PanelKind; slot: QueueJob };

type QueuePanelsProps = { panel: OpenPanel; slots: readonly QueueJob[]; onClose: () => void };

/** The job dialogs, kept open with the last known job data even if the job leaves the page. */
export function QueuePanels({ panel, slots, onClose }: QueuePanelsProps) {
  const action = useJobAction();
  const slot = slots.find((item) => item.id === panel.slot.id) ?? panel.slot;
  const { id } = slot;
  if (panel.kind === "details") {
    return <JobDrawer slot={slot} onClose={onClose} />;
  }
  if (panel.kind === "rename") {
    return (
      <RenameDialog
        name={slot.name}
        onClose={onClose}
        onRename={(name) => {
          action.mutate({ kind: "rename", ids: [id], name });
        }}
      />
    );
  }
  return (
    <DeleteJobsDialog
      names={[slot.name]}
      onClose={onClose}
      onConfirm={(deleteFiles) => {
        action.mutate({ kind: "delete", ids: [id], deleteFiles });
      }}
    />
  );
}
