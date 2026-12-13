import { useQuery } from "@tanstack/react-query";
import type { FormEvent } from "react";
import { ACTION_OPTIONS, DAY_OPTIONS, describeSchedule, formatSchedule, parseSchedule } from "./schedule";
import type { Schedule } from "./schedule";
import { useSetConfig } from "~/api/mutations";
import { configQuery } from "~/api/queries";
import { Button } from "~/components/ui/Button";
import { SelectField, TextField } from "~/components/ui/fields";
import { QueryState } from "~/components/ui/QueryState";

function readLines(misc: unknown): string[] {
  if (typeof misc !== "object" || misc === null || Array.isArray(misc)) {
    return [];
  }
  const lines: unknown = Reflect.get(misc, "schedlines");
  return Array.isArray(lines) ? lines.filter((line): line is string => typeof line === "string") : [];
}

function field(form: FormData, name: string, fallback: string): string {
  const value = form.get(name);
  return typeof value === "string" ? value : fallback;
}

function readSchedule(form: FormData): Schedule {
  const [hour = "0", minute = "0"] = field(form, "time", "00:00").split(":");
  return {
    enabled: true,
    hour: Number(hour),
    minute: Number(minute),
    days: field(form, "days", "1234567"),
    action: field(form, "action", "resume"),
    arg: field(form, "arg", "").trim(),
  };
}

export function ScheduleSection() {
  const { data, error, refetch } = useQuery(configQuery("misc"));
  const setConfig = useSetConfig();
  if (data === undefined) {
    return <QueryState error={error} onRetry={refetch} />;
  }
  const lines = readLines(data);
  const store = (next: string[]) => {
    setConfig.mutate({ section: "misc", keyword: "schedlines", value: next.join(",") });
  };
  const add = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const line = formatSchedule(readSchedule(new FormData(event.currentTarget)));
    store([...lines, line]);
    event.currentTarget.reset();
  };

  return (
    <section aria-label="Scheduling" className="flex flex-col gap-3">
      <h2 className="section-title m-0">Scheduling</h2>
      {lines.length === 0 ? (
        <p className="panel m-0 py-10 text-center text-body text-muted">Empty</p>
      ) : (
        <ul className="panel m-0 list-none p-0">
          {lines.map((line) => {
            const schedule = parseSchedule(line);
            return (
              <li key={line} className="flex items-center gap-4 border-b border-line px-5 py-3 last:border-b-0">
                <span className={`mono flex-1 text-body ${schedule?.enabled === false ? "text-muted" : ""}`}>
                  {schedule ? describeSchedule(schedule) : line}
                </span>
                <Button
                  size="sm"
                  variant="danger"
                  cue="close"
                  aria-label={`Delete ${line}`}
                  onClick={() => {
                    store(lines.filter((other) => other !== line));
                  }}
                >
                  Delete
                </Button>
              </li>
            );
          })}
        </ul>
      )}
      <form
        onSubmit={add}
        aria-label="Add schedule"
        className="panel grid grid-cols-1 items-end gap-4 p-5 sm:grid-cols-[120px_1fr_1fr_1fr_auto]"
      >
        <TextField label="Time" name="time" type="time" defaultValue="06:00" required />
        <SelectField label="Days" name="days" options={[...DAY_OPTIONS]} />
        <SelectField label="Action" name="action" options={[...ACTION_OPTIONS]} />
        <TextField label="Argument" name="arg" autoComplete="off" />
        <Button type="submit" variant="primary">
          Add
        </Button>
      </form>
    </section>
  );
}
