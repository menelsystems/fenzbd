import { useId } from "react";
import type { FormEvent } from "react";
import { Button } from "~/components/ui/Button";
import { Dialog } from "~/components/ui/Dialog";
import { TextField } from "~/components/ui/fields";

type MinutesDialogProps = { onClose: () => void; onSubmit: (minutes: number) => void };

export function MinutesDialog({ onClose, onSubmit }: MinutesDialogProps) {
  const formId = useId();
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const minutes = Number(new FormData(event.currentTarget).get("minutes"));
    if (minutes > 0) {
      onSubmit(minutes);
      onClose();
    }
  };
  return (
    <Dialog
      title="Pause for"
      onClose={onClose}
      footer={
        <>
          <Button cue="close" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" form={formId} variant="primary">
            Pause
          </Button>
        </>
      }
    >
      <form id={formId} onSubmit={submit}>
        <TextField label="Minutes" name="minutes" type="number" min={1} defaultValue={20} required />
      </form>
    </Dialog>
  );
}
