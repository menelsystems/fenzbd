import { useQuery } from "@tanstack/react-query";
import { useId, useState } from "react";
import type { FormEvent } from "react";
import { useSpeedLimit } from "~/api/mutations";
import { overviewQuery } from "~/api/queries";
import { Button } from "~/components/ui/Button";
import { buttonClass } from "~/components/ui/button-class";
import { Dialog } from "~/components/ui/Dialog";
import { TextField } from "~/components/ui/fields";
import { GaugeIcon } from "~/components/ui/icons";
import { Menu } from "~/components/ui/Menu";
import type { MenuItem } from "~/components/ui/Menu";
import { formatSpeed, parseSpeedLimit } from "~/lib/format";

// oxlint-disable-next-line no-magic-numbers -- the preset values are the data
const PRESETS_MB = [5, 10, 25, 50, 100] as const;

type Limit = { bps: number } | { percent: number };

function CustomLimitDialog({ onClose, onSubmit }: { onClose: () => void; onSubmit: (value: Limit) => void }) {
  const formId = useId();
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const value = new FormData(event.currentTarget).get("limit");
    const limit = typeof value === "string" ? parseSpeedLimit(value) : null;
    if (limit) {
      onSubmit(limit);
      onClose();
    }
  };
  return (
    <Dialog
      title="Speed limit"
      onClose={onClose}
      footer={
        <>
          <Button cue="close" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" form={formId} variant="primary">
            Apply
          </Button>
        </>
      }
    >
      <form id={formId} onSubmit={submit}>
        <TextField label="Limit (2M, 500K, 50%)" name="limit" autoComplete="off" required />
      </form>
    </Dialog>
  );
}

export function SpeedLimitControl() {
  const { data: limit } = useQuery({ ...overviewQuery, select: (overview) => overview.speed_limit_bps });
  const setLimit = useSpeedLimit();
  const [custom, setCustom] = useState(false);
  const label = limit ? formatSpeed(limit) : "No limit";

  const items: MenuItem[] = [
    {
      kind: "item",
      label: "No limit",
      checked: !limit,
      onSelect: () => {
        setLimit.mutate(null);
      },
    },
    ...PRESETS_MB.map((mb) => ({
      kind: "item" as const,
      label: `${mb} MB/s`,
      checked: limit === mb * 1024 * 1024,
      onSelect: () => {
        setLimit.mutate({ bps: mb * 1024 * 1024 });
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
    <>
      <Menu
        label={`Speed limit: ${label}`}
        align="end"
        items={items}
        triggerClassName={buttonClass()}
        trigger={
          <>
            <GaugeIcon />
            {label}
          </>
        }
      />
      {custom ? (
        <CustomLimitDialog
          onClose={() => {
            setCustom(false);
          }}
          onSubmit={(value) => {
            setLimit.mutate(value);
          }}
        />
      ) : null}
    </>
  );
}
