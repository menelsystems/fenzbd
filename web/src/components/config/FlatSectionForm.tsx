import { useQuery } from "@tanstack/react-query";
import type { FormEvent } from "react";
import { ConfigFieldInput } from "./ConfigFieldInput";
import { changedKeys, readFields, specsFor } from "./config-fields";
import type { FieldSpec } from "./config-fields";
import { useSetConfigMany } from "~/api/mutations";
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
  /** Inside a disclosure that already shows the title. */
  bare?: boolean;
};

function isItem(value: unknown): value is ConfigItem {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function FlatSectionForm({ section, title, specs, prefix = "", bare = false }: FlatSectionFormProps) {
  const { data, dataUpdatedAt, error, refetch } = useQuery(configQuery(section));
  const setConfig = useSetConfigMany();
  if (!isItem(data)) {
    return data === null ? null : <QueryState error={error} onRetry={refetch} />;
  }
  const fields = (specs ?? specsFor(data, prefix)).filter((spec) => spec.key in data && spec.key.startsWith(prefix));

  const save = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const values = readFields(event.currentTarget, fields);
    const changes = changedKeys(data, values).map((keyword) => ({ section, keyword, value: values[keyword] ?? "" }));
    setConfig.mutate(changes, {
      onSuccess: () => {
        toast(changes.length > 0 ? `Saved ${changes.length}` : "No changes");
      },
    });
  };

  return (
    <form
      key={dataUpdatedAt}
      onSubmit={save}
      aria-label={title}
      className={`flex flex-col gap-5 p-5 ${bare ? "pt-1" : "panel"}`}
    >
      {bare ? null : <h2 className="label m-0">{title}</h2>}
      <div className="grid grid-cols-1 gap-x-6 gap-y-4 md:grid-cols-2">
        {fields.map((spec) => (
          <ConfigFieldInput key={spec.key} spec={spec} value={data[spec.key]} />
        ))}
      </div>
      <div>
        <Button type="submit" variant="primary" disabled={setConfig.isPending}>
          {setConfig.isPending ? "Saving…" : "Save"}
        </Button>
      </div>
    </form>
  );
}
