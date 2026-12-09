import type { FieldSpec } from "./config-fields";
import { CheckField, SelectField, TextField } from "~/components/ui/fields";

type ConfigFieldInputProps = { spec: FieldSpec; value: string; onValue: (key: string, value: string) => void };

/** One controlled input for a config key; booleans are "1"/"0". */
export function ConfigFieldInput({ spec, value, onValue }: ConfigFieldInputProps) {
  if (spec.type === "bool") {
    return (
      <CheckField
        label={spec.label}
        name={spec.key}
        checked={value === "1"}
        onChange={(event) => {
          onValue(spec.key, event.currentTarget.checked ? "1" : "0");
        }}
      />
    );
  }
  if (spec.type === "select") {
    return (
      <SelectField
        label={spec.label}
        name={spec.key}
        options={[...(spec.options ?? [])]}
        value={value}
        onChange={(event) => {
          onValue(spec.key, event.currentTarget.value);
        }}
      />
    );
  }
  return (
    <TextField
      label={spec.label}
      name={spec.key}
      type={spec.type === "list" ? "text" : spec.type}
      value={value}
      onChange={(event) => {
        onValue(spec.key, event.currentTarget.value);
      }}
      autoComplete="off"
      spellCheck={false}
    />
  );
}
