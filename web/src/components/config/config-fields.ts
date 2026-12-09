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

/** Reads `specs` from a form as the strings `set_config` expects. */
export function readFields(form: HTMLFormElement, specs: readonly FieldSpec[]): Record<string, string> {
  const data = new FormData(form);
  const out: Record<string, string> = {};
  for (const spec of specs) {
    const raw = data.get(spec.key);
    if (spec.type === "bool") {
      out[spec.key] = raw === null ? "0" : "1";
    } else if (spec.type === "list") {
      out[spec.key] =
        typeof raw === "string"
          ? raw
              .split(",")
              .map((part) => part.trim())
              .filter(Boolean)
              .join(",")
          : "";
    } else {
      out[spec.key] = typeof raw === "string" ? raw : "";
    }
  }
  return out;
}

/** Keys whose form value differs from the stored one. Masked passwords count as unchanged. */
export function changedKeys(item: ConfigItem, values: Record<string, string>): string[] {
  return Object.entries(values)
    .filter(([key, value]) => {
      const stored = displayValue(item[key]).replaceAll(", ", ",");
      if (/^\*+$/u.test(value)) {
        return false;
      }
      return stored !== value;
    })
    .map(([key]) => key);
}
