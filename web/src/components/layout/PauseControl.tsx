import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { MinutesDialog } from "./MinutesDialog";
import { useGlobalPause } from "~/api/mutations";
import { overviewQuery } from "~/api/queries";
import { Button } from "~/components/ui/Button";
import { buttonClass } from "~/components/ui/button-class";
import { ChevronIcon, PauseIcon, PlayIcon } from "~/components/ui/icons";
import { Menu } from "~/components/ui/Menu";
import type { MenuItem } from "~/components/ui/Menu";
import { formatDuration } from "~/lib/format";

// oxlint-disable-next-line no-magic-numbers -- the preset values are the data
const PRESETS = [5, 15, 30, 60] as const;

export function PauseControl() {
  const { data, dataUpdatedAt } = useQuery({
    ...overviewQuery,
    select: (overview) => ({ paused: overview.paused, until: overview.paused_until }),
  });
  const pause = useGlobalPause();
  const [custom, setCustom] = useState(false);
  const paused = data?.paused ?? false;
  const left = data?.until ? (data.until - dataUpdatedAt) / 1000 : null;

  const items: MenuItem[] = [
    { kind: "heading", label: "Pause for" },
    ...PRESETS.map((minutes) => ({
      kind: "item" as const,
      label: `${minutes} min`,
      onSelect: () => {
        pause.mutate({ kind: "pause_for", minutes });
      },
    })),
    {
      kind: "item",
      label: "Custom…",
      onSelect: () => {
        setCustom(true);
      },
    },
  ];

  return (
    <div className="flex">
      <Button
        className={`rounded-r-none ${paused ? "border-backup/60 text-backup" : ""}`}
        aria-pressed={paused}
        onClick={() => {
          pause.mutate({ kind: paused ? "resume" : "pause" });
        }}
      >
        {paused ? <PlayIcon /> : <PauseIcon />}
        {paused ? "Resume" : "Pause"}
        {paused && left !== null && left > 0 ? <span className="mono text-[12px]">{formatDuration(left)}</span> : null}
      </Button>
      <Menu
        label="Pause for"
        align="end"
        items={items}
        trigger={<ChevronIcon />}
        triggerClassName={`${buttonClass()} -ml-px rounded-l-none px-2.5`}
      />
      {custom ? (
        <MinutesDialog
          onClose={() => {
            setCustom(false);
          }}
          onSubmit={(minutes) => {
            pause.mutate({ kind: "pause_for", minutes });
          }}
        />
      ) : null}
    </div>
  );
}
