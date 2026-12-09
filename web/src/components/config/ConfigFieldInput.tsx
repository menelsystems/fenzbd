import { displayValue, isOn } from "./config-fields";
import type { FieldSpec } from "./config-fields";
import type { ConfigValue } from "~/api/types";
import { CheckField, SelectField, TextField } from "~/components/ui/fields";

/** One uncontrolled input named after its config key; read back with `readFields`. */
export function ConfigFieldInput({ spec, value }: { spec: FieldSpec; value: ConfigValue | undefined }) {
  if (spec.type === "bool") {
    return <CheckField label={spec.label} name={spec.key} defaultChecked={isOn(value)} />;
  }
  if (spec.type === "select") {
    return (
      <SelectField
        label={spec.label}
        name={spec.key}
        options={[...(spec.options ?? [])]}
        defaultValue={displayValue(value)}
      />
    );
  }
  return (
    <TextField
      label={spec.label}
      name={spec.key}
      type={spec.type === "list" ? "text" : spec.type}
      defaultValue={displayValue(value)}
      autoComplete="off"
      spellCheck={false}
    />
  );
}
