import { Button as BaseButton } from "@base-ui/react/button";
import { useId, useState } from "react";
import { useHistoryAction } from "~/api/mutations";
import type { HistorySlot } from "~/api/types";
import { Button } from "~/components/ui/Button";
import { ChevronIcon } from "~/components/ui/icons";
import { categoryLabel, formatDateTime, formatDuration } from "~/lib/format";

function statusClass(status: string): string {
  if (status === "Failed") {
    return "text-bad";
  }
  return status === "Completed" ? "text-fg" : "text-primary";
}

function Details({ slot }: { slot: HistorySlot }) {
  const history = useHistoryAction();
  const failed = slot.status === "Failed";
  return (
    <div className="flex flex-col gap-4 px-4 pt-1 pb-4 sm:pl-11">
      {slot.fail_message ? <p className="m-0 text-[12.5px] text-bad">{slot.fail_message}</p> : null}
      <dl className="m-0 grid grid-cols-[max-content_minmax(0,1fr)] gap-x-5 gap-y-1.5 text-[12.5px]">
        <dt className="text-muted">Location</dt>
        <dd className="mono m-0 [overflow-wrap:anywhere]">{slot.storage || slot.path || "—"}</dd>
        <dt className="text-muted">Download</dt>
        <dd className="mono m-0">{formatDuration(slot.download_time)}</dd>
        <dt className="text-muted">Post-processing</dt>
        <dd className="mono m-0">{formatDuration(slot.postproc_time)}</dd>
        {slot.stage_log.map((stage) => (
          <div key={stage.name} className="contents">
            <dt className="text-muted">{stage.name}</dt>
            <dd className="m-0">
              <ul className="m-0 flex list-none flex-col gap-0.5 p-0 text-dim">
                {stage.actions.map((line) => (
                  <li key={line} className="[overflow-wrap:anywhere]">
                    {line}
                  </li>
                ))}
              </ul>
            </dd>
          </div>
        ))}
      </dl>
      <div className="flex flex-wrap gap-2">
        {failed || slot.retry ? (
          <Button
            size="sm"
            onClick={() => {
              history.mutate({ kind: "retry", id: slot.nzo_id });
            }}
          >
            Retry
          </Button>
        ) : null}
        <Button
          size="sm"
          onClick={() => {
            history.mutate({ kind: "delete", ids: [slot.nzo_id], deleteFiles: false, archive: true });
          }}
        >
          Archive
        </Button>
        <Button
          size="sm"
          variant="danger"
          onClick={() => {
            history.mutate({ kind: "delete", ids: [slot.nzo_id], deleteFiles: failed, archive: false });
          }}
        >
          Delete
        </Button>
      </div>
    </div>
  );
}

export function HistoryRow({ slot }: { slot: HistorySlot }) {
  const [open, setOpen] = useState(false);
  const panelId = useId();
  return (
    <li className="border-b border-line last:border-b-0">
      <BaseButton
        aria-expanded={open}
        aria-controls={panelId}
        onClick={() => {
          setOpen((value) => !value);
        }}
        className="grid w-full cursor-pointer grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-x-3 gap-y-1 px-4 py-3 text-left hover:bg-row sm:grid-cols-[auto_minmax(0,1fr)_90px_90px_130px]"
      >
        <span className={`text-muted transition-transform ${open ? "" : "-rotate-90"}`}>
          <ChevronIcon />
        </span>
        <span className="flex min-w-0 flex-col gap-0.5">
          <span className="mono truncate text-[13px] text-fg">{slot.name}</span>
          <span className="truncate text-[12px] text-muted">
            {[categoryLabel(slot.category), slot.status === "Failed" ? slot.fail_message : slot.action_line]
              .filter(Boolean)
              .join(" · ")}
          </span>
        </span>
        <span className={`text-[12.5px] ${statusClass(slot.status)}`}>{slot.status}</span>
        <span className="mono hidden text-[12.5px] text-dim sm:block">{slot.size}</span>
        <span className="mono hidden text-right text-[12px] text-muted sm:block">
          {slot.completed ? formatDateTime(slot.completed * 1000) : "—"}
        </span>
      </BaseButton>
      <div id={panelId} hidden={!open}>
        {open ? <Details slot={slot} /> : null}
      </div>
    </li>
  );
}
