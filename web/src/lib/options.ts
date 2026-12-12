import { categoryLabel } from "./format";

/** Priorities when adding a job; "" = the category's. */
export const PRIORITY_OPTIONS = [
  { value: "", label: "Category default" },
  { value: "force", label: "Force" },
  { value: "high", label: "High" },
  { value: "normal", label: "Normal" },
  { value: "low", label: "Low" },
  { value: "paused", label: "Paused" },
] as const;

/** Priorities a queued job can be switched to. */
export const JOB_PRIORITIES = [
  { value: "force", label: "Force" },
  { value: "high", label: "High" },
  { value: "normal", label: "Normal" },
  { value: "low", label: "Low" },
] as const;

/** Post-processing when adding a job; "" = the category's. */
export const PP_OPTIONS = [
  { value: "", label: "Category default" },
  { value: "none", label: "Download only" },
  { value: "repair", label: "Repair" },
  { value: "unpack", label: "Repair, unpack" },
  { value: "delete", label: "Repair, unpack, delete" },
] as const;

export const JOB_PP = [
  { value: "none", label: "Download only" },
  { value: "repair", label: "Repair" },
  { value: "unpack", label: "Repair, unpack" },
  { value: "delete", label: "Repair, unpack, delete" },
] as const;

export function categoryOptions(cats: readonly string[]) {
  return cats.map((cat) => ({ value: cat, label: categoryLabel(cat) }));
}
