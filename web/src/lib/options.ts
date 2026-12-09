import { categoryLabel } from "./format";

export const PRIORITY_OPTIONS = [
  { value: "-100", label: "Category default" },
  { value: "2", label: "Force" },
  { value: "1", label: "High" },
  { value: "0", label: "Normal" },
  { value: "-1", label: "Low" },
  { value: "-2", label: "Paused" },
] as const;

/** Priorities a queued job can be switched to (`mode=queue&name=priority`). */
export const JOB_PRIORITIES = [
  { value: 2, label: "Force" },
  { value: 1, label: "High" },
  { value: 0, label: "Normal" },
  { value: -1, label: "Low" },
] as const;

export const PP_OPTIONS = [
  { value: "", label: "Category default" },
  { value: "0", label: "Download only" },
  { value: "1", label: "Repair" },
  { value: "2", label: "Repair, unpack" },
  { value: "3", label: "Repair, unpack, delete" },
] as const;

export const JOB_PP = [
  { value: 0, label: "Download only" },
  { value: 1, label: "Repair" },
  { value: 2, label: "Repair, unpack" },
  { value: 3, label: "Repair, unpack, delete" },
] as const;

export function categoryOptions(cats: readonly string[]) {
  return cats.map((cat) => ({ value: cat, label: categoryLabel(cat) }));
}
