import { useQuery } from "@tanstack/react-query";
import { type FormEvent, useState } from "react";
import { ConfigFieldInput } from "./ConfigFieldInput";
import { type FieldSpec, changedKeys, readFields, specsFor } from "./config-fields";
import { useSetConfig } from "~/api/mutations";
import { configQuery } from "~/api/queries";
import type { ConfigItem } from "~/api/types";
import { Button } from "~/components/ui/Button";
import { QueryState } from "~/components/ui/QueryState";
import { toast } from "~/lib/toast-store";

type FlatSectionFormProps = {
  section: string;
  title: string;
  /** Fields to show; defaults to every key of the section (optionally filtered by prefix). */
  specs?: readonly FieldSpec[];
  prefix?: string;
};

function isItem(value: unknown): value is ConfigItem {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function FlatSectionForm({ section, title, specs, prefix = "" }: FlatSectionFormProps) {
  const { data, dataUpdatedAt, error, refetch } = useQuery(configQuery(section));
  const setConfig = useSetConfig();
  const [saving, setSaving] = useState(false);
  if (!isItem(data)) {
    return data === null ? null : <QueryState error={error} onRetry={refetch} />;
  }
  const fields = (specs ?? specsFor(data, prefix)).filter((spec) => spec.key in data && spec.key.startsWith(prefix));

  const save = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const values = readFields(event.currentTarget, fields);
    const changed = changedKeys(data, values);
    setSaving(true);
    try {
      for (const keyword of changed) {
        // Sequential: each set_config rewrites the ini.
        // oxlint-disable-next-line no-await-in-loop
        await setConfig.mutateAsync({ section, keyword, value: values[keyword] ?? "" });
      }
      toast(changed.length > 0 ? `Saved ${changed.length}` : "No changes");
    } catch {
      // The mutation cache already reported the failure.
    } finally {
      setSaving(false);
    }
  };

  return (
    <form key={dataUpdatedAt} onSubmit={(event) => void save(event)} aria-label={title} className="panel flex flex-col gap-5 p-5">
      <h2 className="label m-0">{title}</h2>
      <div className="grid grid-cols-1 gap-x-6 gap-y-4 md:grid-cols-2">
        {fields.map((spec) => (
          <ConfigFieldInput key={spec.key} spec={spec} value={data[spec.key]} />
        ))}
      </div>
      <div>
        <Button type="submit" variant="primary" disabled={saving}>
          {saving ? "Saving…" : "Save"}
        </Button>
      </div>
    </form>
  );
}
