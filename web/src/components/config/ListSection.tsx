import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import type { ReactNode } from "react";
import type { FieldSpec } from "./config-fields";
import { ItemDialog } from "./ItemDialog";
import { useDeleteConfigItem } from "~/api/mutations";
import { configQuery } from "~/api/queries";
import type { ConfigItem } from "~/api/types";
import { Button } from "~/components/ui/Button";
import { ConfirmDialog } from "~/components/ui/ConfirmDialog";
import { QueryState } from "~/components/ui/QueryState";

export type ListSectionProps = {
  section: string;
  title: string;
  noun: string;
  specs: readonly FieldSpec[];
  defaults: ConfigItem;
  summary: (item: ConfigItem) => string;
  label?: (item: ConfigItem) => string;
  /** Extra per-item content (live server state, actions). */
  extra?: (item: ConfigItem) => ReactNode;
  testable?: boolean;
  protectedNames?: readonly string[];
};

const NONE: readonly string[] = [];

type Editing = { item: ConfigItem; name: string | null };

function itemName(item: ConfigItem): string {
  return String(item["name"] ?? "");
}

export function ListSection({
  section,
  title,
  noun,
  specs,
  defaults,
  summary,
  label = itemName,
  extra,
  testable = false,
  protectedNames = NONE,
}: ListSectionProps) {
  const { data, error, refetch } = useQuery(configQuery(section));
  const remove = useDeleteConfigItem();
  const [editing, setEditing] = useState<Editing | null>(null);
  const [deleting, setDeleting] = useState<string | null>(null);
  const items = Array.isArray(data) ? data : null;
  const locked = new Set(protectedNames);

  return (
    <section aria-label={title} className="flex flex-col gap-3">
      <div className="flex items-center gap-3">
        <h2 className="section-title m-0">{title}</h2>
        <span className="flex-1" />
        <Button
          size="sm"
          cue="open"
          onClick={() => {
            setEditing({ item: defaults, name: null });
          }}
        >
          Add {noun}
        </Button>
      </div>
      {items === null ? <QueryState error={error} onRetry={refetch} /> : null}
      {items?.length === 0 ? <p className="panel m-0 py-10 text-center text-body text-muted">Empty</p> : null}
      {items && items.length > 0 ? (
        <ul className="panel m-0 list-none p-0">
          {items.map((item) => {
            const name = itemName(item);
            return (
              <li
                key={name}
                className="flex flex-wrap items-center gap-x-4 gap-y-2 border-b border-line px-5 py-3.5 last:border-b-0"
              >
                <div className="flex min-w-0 flex-1 flex-col gap-0.5">
                  <span className="font-medium">{label(item)}</span>
                  <span className="mono truncate text-meta text-muted">{summary(item)}</span>
                  {extra?.(item)}
                </div>
                <Button
                  size="sm"
                  cue="open"
                  onClick={() => {
                    setEditing({ item, name });
                  }}
                >
                  Edit
                </Button>
                {locked.has(name) ? null : (
                  <Button
                    size="sm"
                    variant="danger"
                    cue="open"
                    aria-label={`Delete ${label(item)}`}
                    onClick={() => {
                      setDeleting(name);
                    }}
                  >
                    Delete
                  </Button>
                )}
              </li>
            );
          })}
        </ul>
      ) : null}
      {editing ? (
        <ItemDialog
          section={section}
          title={editing.name === null ? `Add ${noun}` : label(editing.item)}
          specs={specs}
          item={editing.item}
          name={editing.name}
          testable={testable}
          onClose={() => {
            setEditing(null);
          }}
        />
      ) : null}
      {deleting === null ? null : (
        <ConfirmDialog
          title={`Delete ${noun}`}
          detail={deleting}
          action="Delete"
          onConfirm={() => {
            remove.mutate({ section, name: deleting });
          }}
          onClose={() => {
            setDeleting(null);
          }}
        />
      )}
    </section>
  );
}
