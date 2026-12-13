import { useState } from "react";
import { Button } from "~/components/ui/Button";
import { Dialog } from "~/components/ui/Dialog";
import { CheckField } from "~/components/ui/fields";

type DeleteJobsDialogProps = {
  names: string[];
  onConfirm: (deleteFiles: boolean) => void;
  onClose: () => void;
};

export function DeleteJobsDialog({ names, onConfirm, onClose }: DeleteJobsDialogProps) {
  const [deleteFiles, setDeleteFiles] = useState(true);
  return (
    <Dialog
      title={names.length === 1 ? "Delete job" : `Delete ${names.length} jobs`}
      onClose={onClose}
      footer={
        <>
          <Button cue="close" onClick={onClose}>
            Cancel
          </Button>
          <Button
            variant="danger"
            cue="close"
            onClick={() => {
              onConfirm(deleteFiles);
              onClose();
            }}
          >
            Delete
          </Button>
        </>
      }
    >
      <ul className="mono m-0 mb-4 flex max-h-48 list-none flex-col gap-1 overflow-auto p-0 text-meta text-dim">
        {names.map((name) => (
          <li key={name} className="truncate">
            {name}
          </li>
        ))}
      </ul>
      <CheckField
        label="Delete downloaded files"
        checked={deleteFiles}
        onCheckedChange={(checked) => {
          setDeleteFiles(checked);
        }}
      />
    </Dialog>
  );
}
