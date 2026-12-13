import { useId, useState } from "react";
import type { FormEvent } from "react";
import { ConfigFieldInput } from "./ConfigFieldInput";
import { currentValues } from "./config-fields";
import type { FieldSpec } from "./config-fields";
import { useSaveConfigItem, useTestServer } from "~/api/mutations";
import type { ConfigItem, TestResult } from "~/api/types";
import { Button } from "~/components/ui/Button";
import { Dialog } from "~/components/ui/Dialog";

type ItemDialogProps = {
  section: string;
  title: string;
  specs: readonly FieldSpec[];
  item: ConfigItem;
  /** Existing item name; new items take theirs from the `name` field. */
  name: string | null;
  testable?: boolean;
  onClose: () => void;
};

function TestLine({ result }: { result: TestResult }) {
  return <output className={`mt-4 block text-meta ${result.result ? "text-fg" : "text-bad"}`}>{result.message}</output>;
}

/** Add/edit dialog for one item of a list section (servers, categories, rss, sorters). */
export function ItemDialog({ section, title, specs, item, name, testable = false, onClose }: ItemDialogProps) {
  const formId = useId();
  const save = useSaveConfigItem();
  const test = useTestServer();
  const [result, setResult] = useState<TestResult | null>(null);
  const [edits, setEdits] = useState<Readonly<Record<string, string>>>({});
  const shown = currentValues(specs, item, edits);
  const onValue = (key: string, value: string) => {
    setEdits((current) => ({ ...current, [key]: value }));
  };
  const values: ConfigItem = { ...shown, name: name ?? shown["name"] ?? "" };

  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    save.mutate({ section, item: values }, { onSuccess: onClose });
  };
  const runTest = () => {
    setResult(null);
    test.mutate(values, { onSuccess: setResult });
  };

  return (
    <Dialog
      title={title}
      wide
      onClose={onClose}
      footer={
        <>
          {testable ? (
            <Button className="mr-auto" onClick={runTest} disabled={test.isPending}>
              {test.isPending ? "Testing…" : "Test"}
            </Button>
          ) : null}
          <Button cue="close" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" form={formId} variant="primary" disabled={save.isPending}>
            Save
          </Button>
        </>
      }
    >
      <form id={formId} onSubmit={submit} className="grid grid-cols-1 gap-x-6 gap-y-4 sm:grid-cols-2">
        {specs
          .filter((spec) => spec.key !== "name" || name === null)
          .map((spec) => (
            <ConfigFieldInput key={spec.key} spec={spec} value={shown[spec.key] ?? ""} onValue={onValue} />
          ))}
      </form>
      {result ? <TestLine result={result} /> : null}
    </Dialog>
  );
}
