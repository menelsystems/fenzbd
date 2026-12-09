import { DeleteJobsDialog } from "./DeleteJobsDialog";
import { JobDrawer } from "./JobDrawer";
import type { PanelKind } from "./queue-context";
import { RenameDialog } from "./RenameDialog";
import { useJobAction } from "~/api/mutations";
import type { QueueSlot } from "~/api/types";

export type OpenPanel = { kind: PanelKind; slot: QueueSlot };

type QueuePanelsProps = { panel: OpenPanel; slots: readonly QueueSlot[]; onClose: () => void };

/** The job dialogs, kept open with the last known job data even if the job leaves the page. */
export function QueuePanels({ panel, slots, onClose }: QueuePanelsProps) {
  const action = useJobAction();
  const slot = slots.find((item) => item.nzo_id === panel.slot.nzo_id) ?? panel.slot;
  const id = slot.nzo_id;
  if (panel.kind === "details") {
    return <JobDrawer slot={slot} onClose={onClose} />;
  }
  if (panel.kind === "rename") {
    return (
      <RenameDialog
        name={slot.filename}
        onClose={onClose}
        onRename={(name) => {
          action.mutate({ kind: "rename", ids: [id], name });
        }}
      />
    );
  }
  return (
    <DeleteJobsDialog
      names={[slot.filename]}
      onClose={onClose}
      onConfirm={(deleteFiles) => {
        action.mutate({ kind: "delete", ids: [id], deleteFiles });
      }}
    />
  );
}
