import { Button } from "./Button";
import { Dialog } from "./Dialog";

type ConfirmDialogProps = { title: string; detail: string; action: string; onConfirm: () => void; onClose: () => void };

export function ConfirmDialog({ title, detail, action, onConfirm, onClose }: ConfirmDialogProps) {
  return (
    <Dialog
      title={title}
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button
            variant="danger"
            onClick={() => {
              onConfirm();
              onClose();
            }}
          >
            {action}
          </Button>
        </>
      }
    >
      {detail ? <p className="mono m-0 text-[12.5px] [overflow-wrap:anywhere] text-dim">{detail}</p> : null}
    </Dialog>
  );
}
