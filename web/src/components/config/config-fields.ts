import type { ConfigItem, ConfigValue } from "~/api/types";
import type { Option } from "~/components/ui/fields";

export type FieldType = "text" | "number" | "password" | "bool" | "select" | "list";

export type FieldSpec = { key: string; label: string; type: FieldType; options?: readonly Option[] };

/** Guesses a field type for options without an explicit spec (SABnzbd stores bools as 0/1). */
export function inferType(key: string, value: ConfigValue | undefined): FieldType {
  if (Array.isArray(value)) {
    return "list";
  }
  if (typeof value === "boolean" || /(?:^enable_|_enable$|_prio_|_enable_)/u.test(key)) {
    return "bool";
  }
  if (/(?:password|_pwd|api_key|_key$|_token)/u.test(key)) {
    return "password";
  }
  return typeof value === "number" ? "number" : "text";
}

export function humanize(key: string): string {
  const text = key.replaceAll("_", " ");
  return text.charAt(0).toUpperCase() + text.slice(1);
}

export function specsFor(item: ConfigItem, prefix = ""): FieldSpec[] {
  return Object.keys(item)
    .toSorted()
    .map((key) => ({
      key,
      label: humanize(prefix && key.startsWith(prefix) ? key.slice(prefix.length) : key),
      type: inferType(key, item[key]),
    }));
}

/** Value as the form shows it. */
export function displayValue(value: ConfigValue | undefined): string {
  if (value === undefined) {
    return "";
  }
  if (Array.isArray(value)) {
    return value.join(", ");
  }
  if (typeof value === "boolean") {
    return value ? "1" : "0";
  }
  return String(value);
}

export function isOn(value: ConfigValue | undefined): boolean {
  return value === true || value === 1 || value === "1";
}

/** A stored value as the string the form edits and `set_config` takes. */
export function formValue(spec: FieldSpec, value: ConfigValue | undefined): string {
  if (spec.type === "bool") {
    return isOn(value) ? "1" : "0";
  }
  return spec.type === "list" ? displayValue(value).replaceAll(", ", ",") : displayValue(value);
}

/** Normalises what the user typed (lists lose blanks and stray spaces). */
function normalise(spec: FieldSpec, raw: string): string {
  if (spec.type !== "list") {
    return raw;
  }
  return raw
    .split(",")
    .map((part) => part.trim())
    .filter(Boolean)
    .join(",");
}

/** Current form values: stored values overlaid with the user's edits. */
export function currentValues(
  specs: readonly FieldSpec[],
  item: ConfigItem,
  edits: Readonly<Record<string, string>>,
): Record<string, string> {
  return Object.fromEntries(specs.map((spec) => [spec.key, edits[spec.key] ?? formValue(spec, item[spec.key])]));
}

/** Edited keys whose value differs from the stored one; masked passwords count as unchanged. */
export function pendingChanges(
  specs: readonly FieldSpec[],
  item: ConfigItem,
  edits: Readonly<Record<string, string>>,
): Record<string, string> {
  const out: Record<string, string> = {};
  for (const spec of specs) {
    const edit = edits[spec.key];
    if (edit !== undefined && !/^\*+$/u.test(edit)) {
      const value = normalise(spec, edit);
      if (value !== formValue(spec, item[spec.key])) {
        out[spec.key] = value;
      }
    }
  }
  return out;
}
