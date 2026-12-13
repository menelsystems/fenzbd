import { useId } from "react";
import type { FormEvent } from "react";
import { Button } from "~/components/ui/Button";
import { Dialog } from "~/components/ui/Dialog";
import { TextField } from "~/components/ui/fields";

type RenameDialogProps = { name: string; onRename: (name: string) => void; onClose: () => void };

export function RenameDialog({ name, onRename, onClose }: RenameDialogProps) {
  const formId = useId();
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const next = new FormData(event.currentTarget).get("name");
    if (typeof next === "string" && next.trim() && next.trim() !== name) {
      onRename(next.trim());
    }
    onClose();
  };
  return (
    <Dialog
      title="Rename"
      wide
      onClose={onClose}
      footer={
        <>
          <Button cue="close" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" form={formId} variant="primary">
            Rename
          </Button>
        </>
      }
    >
      <form id={formId} onSubmit={submit}>
        <TextField label="Name" name="name" defaultValue={name} required autoComplete="off" className="mono" />
      </form>
    </Dialog>
  );
}
