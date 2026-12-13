import { Button as BaseButton } from "@base-ui/react/button";
import { useId, useState } from "react";
import { useHistoryAction } from "~/api/mutations";
import type { HistoryEntry, JobState } from "~/api/types";
import { STATE_LABELS } from "~/components/queue/queue-model";
import { Button } from "~/components/ui/Button";
import { ChevronIcon } from "~/components/ui/icons";
import { categoryLabel, formatBytes, formatDateTime, formatDuration } from "~/lib/format";

function stateClass(state: JobState): string {
  if (state === "failed") {
    return "text-bad";
  }
  return state === "completed" ? "text-fg" : "text-primary";
}

function Details({ slot }: { slot: HistoryEntry }) {
  const history = useHistoryAction();
  const failed = slot.state === "failed";
  return (
    <div className="flex flex-col gap-4 px-4 pt-1 pb-4 sm:pl-11">
      {slot.fail_message ? <p className="m-0 text-meta text-bad">{slot.fail_message}</p> : null}
      <dl className="m-0 grid grid-cols-[max-content_minmax(0,1fr)] gap-x-5 gap-y-1.5 text-meta">
        <dt className="text-muted">Location</dt>
        <dd className="mono m-0 [overflow-wrap:anywhere]">{slot.storage || slot.path || "—"}</dd>
        <dt className="text-muted">Download</dt>
        <dd className="mono m-0">{formatDuration(slot.download_secs)}</dd>
        <dt className="text-muted">Post-processing</dt>
        <dd className="mono m-0">{formatDuration(slot.postprocessing_secs)}</dd>
        {slot.stages.map((stage) => (
          <div key={stage.name} className="contents">
            <dt className="text-muted">{stage.name}</dt>
            <dd className="m-0">
              <ul className="m-0 flex list-none flex-col gap-0.5 p-0 text-dim">
                {stage.lines.map((line) => (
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
        {slot.retryable ? (
          <Button
            size="sm"
            onClick={() => {
              history.mutate({ kind: "retry", id: slot.id });
            }}
          >
            Retry
          </Button>
        ) : null}
        <Button
          size="sm"
          variant="danger"
          cue="close"
          onClick={() => {
            history.mutate({ kind: "delete", ids: [slot.id], deleteFiles: failed });
          }}
        >
          Delete
        </Button>
      </div>
    </div>
  );
}

export function HistoryRow({ slot }: { slot: HistoryEntry }) {
  const [open, setOpen] = useState(false);
  const panelId = useId();
  return (
    <li className="border-b border-line last:border-b-0">
      <BaseButton
        aria-expanded={open}
        aria-controls={panelId}
        data-cuelume-tap={open ? "close" : "open"}
        data-cuelume-emphasis="subtle"
        onClick={() => {
          setOpen((value) => !value);
        }}
        className="grid w-full cursor-pointer grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-x-3 gap-y-1 px-4 py-3 text-left hover:bg-row sm:grid-cols-[auto_minmax(0,1fr)_90px_90px_130px]"
      >
        <span className={`text-muted transition-transform ${open ? "" : "-rotate-90"}`}>
          <ChevronIcon />
        </span>
        <span className="flex min-w-0 flex-col gap-0.5">
          <span className="mono truncate text-body text-fg">{slot.name}</span>
          <span className="truncate text-meta text-muted">
            {[categoryLabel(slot.category ?? ""), slot.state === "failed" ? slot.fail_message : slot.action]
              .filter(Boolean)
              .join(" · ")}
          </span>
        </span>
        <span className={`text-meta ${stateClass(slot.state)}`}>{STATE_LABELS[slot.state]}</span>
        <span className="mono hidden text-meta text-dim sm:block">{formatBytes(slot.size_bytes)}</span>
        <span className="mono hidden text-right text-meta text-muted sm:block">
          {slot.completed_at === null ? "—" : formatDateTime(slot.completed_at)}
        </span>
      </BaseButton>
      <div id={panelId} hidden={!open}>
        {open ? <Details slot={slot} /> : null}
      </div>
    </li>
  );
}
