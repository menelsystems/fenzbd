import { useId, useState } from "react";
import type { ComponentType, FormEvent, ReactNode } from "react";
import { FieldInput } from "./FieldInput";
import { NAME, displayParts, forItem, groupAt, lockedBy, toPatchValue } from "./settings-model";
import type { Collection, Tree } from "./settings-model";
import { useUpdateSettings } from "~/api/mutations";
import type { SettingsField, SettingsGroup, SettingsView } from "~/api/types";
import { Button } from "~/components/ui/Button";
import { ConfirmDialog } from "~/components/ui/ConfirmDialog";
import { Dialog } from "~/components/ui/Dialog";
import { TextField } from "~/components/ui/fields";

const NOUNS: Readonly<Record<Collection, string>> = {
  servers: "server",
  categories: "category",
  feeds: "feed",
  schedules: "schedule",
  sorters: "rule",
  indexers: "indexer",
};

const TITLES: Readonly<Record<Collection, string>> = {
  servers: "Servers",
  categories: "Categories",
  feeds: "Feeds",
  schedules: "Schedules",
  sorters: "Sorting rules",
  indexers: "Indexers",
};

type CollectionSectionProps = {
  collection: Collection;
  groups: readonly SettingsGroup[];
  view: SettingsView;
  /** One line under an item's name. */
  summary: (item: Tree) => string;
  /** The name shown for an item. */
  label?: (name: string, item: Tree) => string;
  /** Extra content per item name (live server state). */
  extras?: Readonly<Record<string, ReactNode>>;
  /** Extra dialog footer content (a connection test), given the item's name and values. */
  DialogAction?: ComponentType<{ name: string; values: Tree }>;
};

type Editing = { name: string | null };

function itemsOf(view: SettingsView, collection: Collection): [string, Tree][] {
  const items = view.values[collection] as Record<string, Tree>;
  return Object.entries(items);
}

function plainLabel(name: string): string {
  return name;
}

function defaultsOf(fields: readonly SettingsField[]): Tree {
  const out: Tree = {};
  for (const field of fields) {
    out[field.path.split(".").at(-1) ?? ""] = field.default;
  }
  return out;
}

type ItemDialogProps = {
  collection: Collection;
  /** The item's label, for an existing item. */
  title: string | null;
  fields: readonly SettingsField[];
  view: SettingsView;
  name: string | null;
  existing: readonly string[];
  onClose: () => void;
  Action: CollectionSectionProps["DialogAction"];
};

function ItemDialog({ collection, title, fields, view, name, existing, onClose, Action }: ItemDialogProps) {
  const formId = useId();
  const update = useUpdateSettings();
  const [newName, setNewName] = useState("");
  const [edits, setEdits] = useState<Readonly<Record<string, unknown>>>({});
  const itemName = name ?? newName.trim();
  const current: Tree =
    name === null ? defaultsOf(fields) : ((view.values[collection] as Record<string, Tree>)[name] ?? {});
  const taken = name === null && existing.includes(itemName);
  const onEdit = (path: string, value: unknown) => {
    setEdits((all) => ({ ...all, [path]: value }));
  };
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (itemName === "" || taken) {
      return;
    }
    // Nested by hand: item names may contain dots (`news.example.com`).
    const item: Tree = {};
    for (const field of fields) {
      const key = field.path.split(".").at(-1) ?? "";
      if (key in edits) {
        item[key] = toPatchValue(field, edits[key]);
      }
    }
    update.mutate({ [collection]: { [itemName]: item } }, { onSuccess: onClose });
  };
  const shownValues: Tree = { ...current, ...edits };
  return (
    <Dialog
      title={title ?? `Add ${NOUNS[collection]}`}
      wide
      onClose={onClose}
      footer={
        <>
          {Action ? (
            <span className="mr-auto">
              <Action name={itemName} values={shownValues} />
            </span>
          ) : null}
          <Button cue="close" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" form={formId} variant="primary" disabled={update.isPending || itemName === "" || taken}>
            Save
          </Button>
        </>
      }
    >
      <form id={formId} onSubmit={submit} className="grid grid-cols-1 gap-x-6 gap-y-4 sm:grid-cols-2">
        {name === null ? (
          <TextField
            label="Name"
            note={taken ? "Taken" : undefined}
            value={newName}
            required
            onChange={(change) => {
              setNewName(change.currentTarget.value);
            }}
            autoComplete="off"
            spellCheck={false}
            className="sm:col-span-2"
          />
        ) : null}
        {displayParts(fields)
          .flat()
          .map((template) => {
            const key = template.path.split(".").at(-1) ?? "";
            const field = forItem(template, itemName || NAME);
            return (
              <FieldInput
                key={key}
                field={{ ...field, path: key }}
                value={current[key]}
                edit={edits[key]}
                onEdit={onEdit}
                lockedBy={name === null ? undefined : lockedBy(view.locked, field.path)}
              />
            );
          })}
      </form>
    </Dialog>
  );
}

/** A named collection (servers, categories…): a list with add, edit and delete. */
export function CollectionSection({
  collection,
  groups,
  view,
  summary,
  label = plainLabel,
  extras,
  DialogAction,
}: CollectionSectionProps) {
  const update = useUpdateSettings();
  const [editing, setEditing] = useState<Editing | null>(null);
  const [deleting, setDeleting] = useState<string | null>(null);
  const fields = groupAt(groups, `${collection}.${NAME}`)?.fields ?? [];
  const items = itemsOf(view, collection);
  const noun = NOUNS[collection];
  return (
    <section aria-label={TITLES[collection]} className="flex flex-col gap-3">
      <div className="flex items-center gap-3">
        <h2 className="section-title m-0">{TITLES[collection]}</h2>
        <span className="flex-1" />
        <Button
          size="sm"
          cue="open"
          onClick={() => {
            setEditing({ name: null });
          }}
        >
          Add {noun}
        </Button>
      </div>
      {items.length === 0 ? <p className="panel m-0 py-10 text-center text-body text-muted">None</p> : null}
      {items.length > 0 ? (
        <ul className="panel m-0 list-none p-0">
          {items.map(([name, item]) => {
            const locked = lockedBy(view.locked, `${collection}.${name}`);
            // The default category always exists.
            const permanent = collection === "categories" && name === "default";
            return (
              <li
                key={name}
                className="flex flex-wrap items-center gap-x-4 gap-y-2 border-b border-line px-5 py-3.5 last:border-b-0"
              >
                <div className="flex min-w-0 flex-1 flex-col gap-0.5">
                  <span className="font-medium">{label(name, item)}</span>
                  <span className="mono truncate text-meta text-muted">{summary(item)}</span>
                  {extras?.[name]}
                </div>
                <Button
                  size="sm"
                  cue="open"
                  onClick={() => {
                    setEditing({ name });
                  }}
                >
                  Edit
                </Button>
                {permanent ? null : (
                  <Button
                    size="sm"
                    variant="danger"
                    cue="open"
                    disabled={locked !== undefined}
                    aria-label={`Delete ${label(name, item)}`}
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
          collection={collection}
          title={
            editing.name === null ? null : label(editing.name, items.find(([name]) => name === editing.name)?.[1] ?? {})
          }
          fields={fields}
          view={view}
          name={editing.name}
          existing={items.map(([name]) => name)}
          Action={DialogAction}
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
            update.mutate({ [collection]: { [deleting]: null } });
          }}
          onClose={() => {
            setDeleting(null);
          }}
        />
      )}
    </section>
  );
}
