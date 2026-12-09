import { useId, useRef, useState } from "react";
import type { FormEvent } from "react";
import { ConfigFieldInput } from "./ConfigFieldInput";
import { readFields } from "./config-fields";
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
  return (
    <output className={`mt-4 block text-[12.5px] ${result.result ? "text-fg" : "text-bad"}`}>{result.message}</output>
  );
}

/** Add/edit dialog for one item of a list section (servers, categories, rss, sorters). */
export function ItemDialog({ section, title, specs, item, name, testable = false, onClose }: ItemDialogProps) {
  const formId = useId();
  const formRef = useRef<HTMLFormElement | null>(null);
  const save = useSaveConfigItem();
  const test = useTestServer();
  const [result, setResult] = useState<TestResult | null>(null);

  const values = (form: HTMLFormElement): ConfigItem => {
    const read: ConfigItem = readFields(form, specs);
    return { ...read, name: name ?? String(read["name"] ?? "") };
  };
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    save.mutate({ section, item: values(event.currentTarget) }, { onSuccess: onClose });
  };
  const runTest = () => {
    if (formRef.current) {
      setResult(null);
      test.mutate(values(formRef.current), { onSuccess: setResult });
    }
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
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" form={formId} variant="primary" disabled={save.isPending}>
            Save
          </Button>
        </>
      }
    >
      <form id={formId} ref={formRef} onSubmit={submit} className="grid grid-cols-1 gap-x-6 gap-y-4 sm:grid-cols-2">
        {specs
          .filter((spec) => spec.key !== "name" || name === null)
          .map((spec) => (
            <ConfigFieldInput key={spec.key} spec={spec} value={item[spec.key]} />
          ))}
      </form>
      {result ? <TestLine result={result} /> : null}
    </Dialog>
  );
}
