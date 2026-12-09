/** SABnzbd `schedlines` entries: `enabled minute hour days action [argument]`. */
export type Schedule = { enabled: boolean; minute: number; hour: number; days: string; action: string; arg: string };

export const DAY_OPTIONS = [
  { value: "1234567", label: "Daily" },
  { value: "12345", label: "Weekdays" },
  { value: "67", label: "Weekends" },
  { value: "1", label: "Monday" },
  { value: "2", label: "Tuesday" },
  { value: "3", label: "Wednesday" },
  { value: "4", label: "Thursday" },
  { value: "5", label: "Friday" },
  { value: "6", label: "Saturday" },
  { value: "7", label: "Sunday" },
] as const;

export const ACTION_OPTIONS = [
  { value: "resume", label: "Resume" },
  { value: "pause", label: "Pause" },
  { value: "pause_all", label: "Pause all" },
  { value: "speedlimit", label: "Speed limit" },
  { value: "pause_post", label: "Pause post-processing" },
  { value: "resume_post", label: "Resume post-processing" },
  { value: "enable_server", label: "Enable server" },
  { value: "disable_server", label: "Disable server" },
  { value: "rss_scan", label: "Read RSS" },
  { value: "remove_failed", label: "Remove failed" },
  { value: "remove_completed", label: "Remove completed" },
] as const;

export function parseSchedule(line: string): Schedule | null {
  const [enabled, minute, hour, days, action, ...rest] = line.trim().split(/\s+/u);
  if (action === undefined || days === undefined) {
    return null;
  }
  return {
    enabled: enabled !== "0",
    minute: Number(minute),
    hour: Number(hour),
    days,
    action,
    arg: rest.join(" "),
  };
}

export function formatSchedule(schedule: Schedule): string {
  const parts = [
    schedule.enabled ? "1" : "0",
    String(schedule.minute),
    String(schedule.hour),
    schedule.days,
    schedule.action,
  ];
  if (schedule.arg) {
    parts.push(schedule.arg);
  }
  return parts.join(" ");
}

export function describeSchedule(schedule: Schedule): string {
  const time = `${String(schedule.hour).padStart(2, "0")}:${String(schedule.minute).padStart(2, "0")}`;
  const days = DAY_OPTIONS.find((option) => option.value === schedule.days)?.label ?? schedule.days;
  const action = ACTION_OPTIONS.find((option) => option.value === schedule.action)?.label ?? schedule.action;
  return [time, days, schedule.arg ? `${action} ${schedule.arg}` : action].join(" · ");
}
