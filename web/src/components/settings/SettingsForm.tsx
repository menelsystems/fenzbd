import { useState } from "react";
import type { FormEvent } from "react";
import { FieldInput } from "./FieldInput";
import { NOT_IN_FORMS, buildPatch, displayParts, getAt, groupAt, lockedBy, toPatchValue } from "./settings-model";
import { useUpdateSettings } from "~/api/mutations";
import type { SettingsGroup, SettingsView } from "~/api/types";
import { Button } from "~/components/ui/Button";
import { toast } from "~/lib/toast-store";

type SettingsFormProps = {
  groups: readonly SettingsGroup[];
  view: SettingsView;
  /** Group paths to show, in order. */
  paths: readonly string[];
  /** Aria label of the form. */
  title: string;
};

function saveLabel(pending: boolean, count: number): string {
  if (pending) {
    return "Saving…";
  }
  return count > 0 ? `Save ${count}` : "Save";
}

/** The fields of some groups, saved together. Only changed fields are sent. */
export function SettingsForm({ groups, view, paths, title }: SettingsFormProps) {
  const update = useUpdateSettings();
  const [edits, setEdits] = useState<Readonly<Record<string, unknown>>>({});
  const shown = paths.map((path) => groupAt(groups, path)).filter((group) => group !== undefined);
  const fields = shown.flatMap((group) => group.fields);
  const count = Object.keys(edits).length;
  const onEdit = (path: string, value: unknown) => {
    setEdits((current) => ({ ...current, [path]: value }));
  };
  const save = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (count === 0) {
      return;
    }
    const byPath = new Map(fields.map((field) => [field.path, field]));
    const values: Record<string, unknown> = {};
    for (const [path, value] of Object.entries(edits)) {
      const field = byPath.get(path);
      values[path] = field ? toPatchValue(field, value) : value;
    }
    update.mutate(buildPatch(values), {
      onSuccess: () => {
        setEdits({});
        toast(`Saved ${count}`);
      },
    });
  };
  return (
    <form onSubmit={save} aria-label={title} className="flex flex-col gap-6">
      {shown.map((group, index) => (
        <section key={group.path} aria-label={group.label} className="panel flex flex-col gap-4 p-5">
          {index === 0 && shown.length === 1 ? null : <h2 className="section-title m-0">{group.label}</h2>}
          {displayParts(group.fields.filter((field) => !NOT_IN_FORMS.has(field.path))).map((part) => (
            // Inputs first, then the toggles, each in their own grid so rows line up.
            <div key={part[0]?.path} className="grid grid-cols-1 gap-x-6 gap-y-4 sm:grid-cols-2">
              {part.map((field) => (
                <FieldInput
                  key={field.path}
                  field={field}
                  value={getAt(view.values, field.path)}
                  edit={edits[field.path]}
                  onEdit={onEdit}
                  lockedBy={lockedBy(view.locked, field.path)}
                />
              ))}
            </div>
          ))}
        </section>
      ))}
      <div className="flex gap-2">
        <Button type="submit" variant="primary" disabled={update.isPending || count === 0}>
          {saveLabel(update.isPending, count)}
        </Button>
        {count > 0 ? (
          <Button
            onClick={() => {
              setEdits({});
            }}
          >
            Discard
          </Button>
        ) : null}
      </div>
    </form>
  );
}
