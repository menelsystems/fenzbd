import { MASK, formatSize, humanize, isSize, labelWithUnit, splitList } from "./settings-model";
import { Collapsible } from "@base-ui/react/collapsible";
import { useState } from "react";
import type { ReactNode } from "react";
import type { FeedFilter, SettingsField } from "~/api/types";
import { Button } from "~/components/ui/Button";
import { CheckField, Note, SelectField, TextField } from "~/components/ui/fields";

type FieldInputProps = {
  field: SettingsField;
  /** The effective value. */
  value: unknown;
  /** The unsaved edit, if any. */
  edit: unknown;
  onEdit: (path: string, value: unknown) => void;
  /** The variable that sets it, when the environment does. */
  lockedBy: string | undefined;
};

const DAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"] as const;
// oxlint-disable-next-line no-magic-numbers -- the days of the week are the data
const EVERY_DAY = [1, 2, 3, 4, 5, 6, 7] as const;
const PRIORITIES = [
  { value: "off", label: "Off" },
  { value: "-2", label: "Lowest" },
  { value: "-1", label: "Low" },
  { value: "0", label: "Normal" },
  { value: "1", label: "High" },
  { value: "2", label: "Emergency" },
] as const;

function text(value: unknown): string {
  if (value === null || value === undefined) {
    return "";
  }
  if (Array.isArray(value)) {
    return value.map(String).join(", ");
  }
  return typeof value === "object" ? JSON.stringify(value) : String(value);
}

function asTree(value: unknown): Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value) ? (value as Record<string, unknown>) : {};
}

function asArray(value: unknown): unknown[] {
  return Array.isArray(value) ? value : [];
}

/** Weekday toggles for a schedule; empty means every day. */
function DaysInput({
  field,
  current,
  onEdit,
  disabled,
}: {
  field: SettingsField;
  current: unknown;
  onEdit: FieldInputProps["onEdit"];
  disabled: boolean;
}) {
  const days = asArray(current).map(Number);
  return (
    <fieldset className="m-0 flex flex-col gap-1.5 border-0 p-0 sm:col-span-2">
      <legend className="mb-1.5 text-meta text-muted">{field.label}</legend>
      <div className="flex flex-wrap gap-x-4">
        {DAYS.map((day, index) => {
          const number = index + 1;
          return (
            <CheckField
              key={day}
              label={day}
              disabled={disabled}
              checked={days.length === 0 || days.includes(number)}
              onCheckedChange={(on) => {
                const all: number[] = days.length === 0 ? [...EVERY_DAY] : days;
                const next = on ? [...all, number] : all.filter((day2) => day2 !== number);
                const sorted = [...new Set(next)].toSorted((left, right) => left - right);
                // At least one day: none would read as "every day".
                if (sorted.length > 0) {
                  onEdit(field.path, sorted.length === DAYS.length ? [] : sorted);
                }
              }}
            />
          );
        })}
      </div>
    </fieldset>
  );
}

/** Per-event priorities (Prowl, Pushover) or URLs (webhooks). */
function EventsInput({
  field,
  current,
  onEdit,
  disabled,
}: {
  field: SettingsField;
  current: unknown;
  onEdit: FieldInputProps["onEdit"];
  disabled: boolean;
}) {
  const map = asTree(current);
  const urls = field.path.endsWith("event_urls");
  const set = (event: string, value: unknown) => {
    const rest = Object.fromEntries(Object.entries(map).filter(([key]) => key !== event));
    onEdit(field.path, value === undefined ? rest : { ...rest, [event]: value });
  };
  const rows = (
    <div className="grid grid-cols-1 gap-x-6 gap-y-3 sm:grid-cols-2">
      {field.choices.map((event) =>
        urls ? (
          <TextField
            key={event}
            label={humanize(event)}
            disabled={disabled}
            value={text(map[event])}
            onChange={(change) => {
              const list = splitList(change.currentTarget.value);
              set(event, list.length > 0 ? list : undefined);
            }}
            autoComplete="off"
            spellCheck={false}
          />
        ) : (
          <SelectField
            key={event}
            label={humanize(event)}
            disabled={disabled}
            options={PRIORITIES}
            value={map[event] === undefined ? "off" : String(map[event])}
            onValueChange={(next) => {
              set(event, next === "off" ? undefined : Number(next));
            }}
          />
        ),
      )}
    </div>
  );
  if (urls) {
    // Rarely used: folded away, with how many are set.
    const count = Object.keys(map).length;
    return (
      <Collapsible.Root className="flex flex-col gap-3 sm:col-span-2">
        <Collapsible.Trigger className="group flex w-fit cursor-pointer items-center gap-2 text-meta text-muted hover:text-fg">
          <span className="transition-transform duration-100 group-data-panel-open:rotate-90">›</span>
          {field.label}
          {count > 0 ? <span className="mono">{count}</span> : null}
        </Collapsible.Trigger>
        <Collapsible.Panel className="flex flex-col gap-2">
          {field.note ? (
            <p className="m-0 text-caption text-muted">
              <Note text={field.note} />
            </p>
          ) : null}
          {rows}
        </Collapsible.Panel>
      </Collapsible.Root>
    );
  }
  return (
    <fieldset className="m-0 flex flex-col gap-1.5 border-0 p-0 sm:col-span-2">
      <legend className="mb-1.5 text-meta text-muted">{field.label}</legend>
      {field.note ? (
        <p className="m-0 mb-1 text-caption text-muted">
          <Note text={field.note} />
        </p>
      ) : null}
      {rows}
    </fieldset>
  );
}

const FILTER_KINDS = [
  "accept",
  "must_match",
  "reject",
  "category",
  "at_most",
  "at_least",
  "from",
  "from_show",
] as const satisfies readonly FeedFilter["kind"][];

const NEW_FILTER: FeedFilter = {
  enabled: true,
  kind: "accept",
  value: "",
  category: "",
  priority: "default",
  post_processing: "default",
  script: "",
};

/** A feed's filters, in order: type, value and whether it is on. */
function FiltersInput({
  field,
  current,
  onEdit,
  disabled,
}: {
  field: SettingsField;
  current: unknown;
  onEdit: FieldInputProps["onEdit"];
  disabled: boolean;
}) {
  const filters = asArray(current) as FeedFilter[];
  // Filters have no identity of their own; rows get ids that follow adds and removes.
  const [ids, setIds] = useState<readonly string[]>(() => filters.map(() => crypto.randomUUID()));
  const set = (next: FeedFilter[]) => {
    onEdit(field.path, next);
  };
  return (
    <fieldset className="m-0 flex flex-col gap-2 border-0 p-0 sm:col-span-2">
      <legend className="mb-1.5 text-meta text-muted">{field.label}</legend>
      {field.note ? (
        <p className="m-0 mb-1 text-caption text-muted">
          <Note text={field.note} />
        </p>
      ) : null}
      {filters.map((filter, index) => (
        <div
          key={ids[index] ?? filter.value}
          className="grid grid-cols-[minmax(0,10rem)_minmax(0,1fr)_auto_auto] items-end gap-3"
        >
          <SelectField
            label="Type"
            disabled={disabled}
            options={FILTER_KINDS.map((kind) => ({ value: kind, label: humanize(kind) }))}
            value={filter.kind}
            onValueChange={(kind) => {
              set(filters.map((item, at) => (at === index ? { ...item, kind: kind as FeedFilter["kind"] } : item)));
            }}
          />
          <TextField
            label="Value"
            disabled={disabled}
            value={filter.value}
            onChange={(change) => {
              const { value } = change.currentTarget;
              set(filters.map((item, at) => (at === index ? { ...item, value } : item)));
            }}
            autoComplete="off"
            spellCheck={false}
          />
          <CheckField
            label="On"
            disabled={disabled}
            checked={filter.enabled}
            onCheckedChange={(enabled) => {
              set(filters.map((item, at) => (at === index ? { ...item, enabled } : item)));
            }}
          />
          <Button
            size="sm"
            variant="danger"
            disabled={disabled}
            aria-label={`Remove filter ${index + 1}`}
            onClick={() => {
              setIds(ids.filter((_id, at) => at !== index));
              set(filters.filter((_item, at) => at !== index));
            }}
          >
            Remove
          </Button>
        </div>
      ))}
      <div>
        <Button
          size="sm"
          disabled={disabled}
          onClick={() => {
            setIds([...ids, crypto.randomUUID()]);
            set([...filters, NEW_FILTER]);
          }}
        >
          Add filter
        </Button>
      </div>
    </fieldset>
  );
}

type NumberInputProps = Omit<FieldInputProps, "lockedBy"> & {
  label: string;
  note: string | undefined;
  disabled: boolean;
};

/** A number; byte sizes are shown and typed with units (`100M`). */
function NumberInput({ field, value, edit, onEdit, label, note, disabled }: NumberInputProps) {
  const size = isSize(field);
  let shown = text(edit === undefined ? value : edit);
  if (typeof edit === "string") {
    shown = edit;
  } else if (size && typeof value === "number") {
    shown = formatSize(value);
  }
  return (
    <TextField
      label={field.unit === "bps" ? `${label} (per second)` : label}
      note={note}
      name={field.path}
      disabled={disabled}
      type={size ? "text" : "number"}
      value={shown}
      onChange={(change) => {
        onEdit(field.path, change.currentTarget.value);
      }}
      autoComplete="off"
      spellCheck={false}
    />
  );
}

/** One setting, as its kind calls for. */
type KindProps = {
  field: SettingsField;
  value: unknown;
  edit: unknown;
  current: unknown;
  onEdit: FieldInputProps["onEdit"];
  label: string;
  note: string | undefined;
  disabled: boolean;
};

function BoolInput({ field, current, onEdit, label, note, disabled }: KindProps) {
  return (
    <CheckField
      label={label}
      note={note}
      name={field.path}
      disabled={disabled}
      checked={current === true}
      onCheckedChange={(checked) => {
        onEdit(field.path, checked);
      }}
    />
  );
}

function ChoiceInput({ field, current, onEdit, label, note, disabled }: KindProps) {
  return (
    <SelectField
      label={label}
      note={note}
      name={field.path}
      disabled={disabled}
      options={field.choices.map((choice) => ({ value: choice, label: humanize(choice) }))}
      value={text(current)}
      onValueChange={(next) => {
        onEdit(field.path, next);
      }}
    />
  );
}

function MultiChoiceInput({ field, current, onEdit, label, note, disabled }: KindProps) {
  const chosen = asArray(current).map(String);
  const picked = new Set(chosen);
  return (
    <fieldset className="m-0 flex flex-col gap-1.5 border-0 p-0 sm:col-span-2">
      <legend className="mb-1.5 text-meta text-muted">{label}</legend>
      {note ? (
        <p className="m-0 mb-1 text-caption text-muted">
          <Note text={note} />
        </p>
      ) : null}
      <div className="flex flex-wrap gap-x-4">
        {field.choices.map((choice) => (
          <CheckField
            key={choice}
            label={humanize(choice)}
            disabled={disabled}
            checked={picked.has(choice)}
            onCheckedChange={(on) => {
              onEdit(field.path, on ? [...chosen, choice] : chosen.filter((other) => other !== choice));
            }}
          />
        ))}
      </div>
    </fieldset>
  );
}

function ListInput({ field, edit, current, onEdit, label, note, disabled }: KindProps) {
  return (
    <TextField
      label={label}
      note={note}
      name={field.path}
      disabled={disabled}
      value={typeof edit === "string" ? edit : text(current)}
      onChange={(change) => {
        onEdit(field.path, change.currentTarget.value);
      }}
      autoComplete="off"
      spellCheck={false}
    />
  );
}

function TextInput({ field, current, edit, onEdit, label, note, disabled }: KindProps) {
  // A set secret arrives masked: show it empty, so typing replaces it rather than adding to it.
  const masked = field.secret && edit === undefined && current === MASK;
  return (
    <TextField
      label={label}
      note={note}
      name={field.path}
      disabled={disabled}
      type={field.secret ? "password" : "text"}
      value={masked ? "" : text(current)}
      placeholder={masked ? "Unchanged" : undefined}
      onChange={(change) => {
        onEdit(field.path, change.currentTarget.value);
      }}
      autoComplete={field.secret ? "new-password" : "off"}
      spellCheck={false}
    />
  );
}

function MapInput({ field, current, onEdit, disabled }: KindProps) {
  return <EventsInput field={field} current={current} onEdit={onEdit} disabled={disabled} />;
}

function NumberKindInput({ field, value, edit, onEdit, label, note, disabled }: KindProps) {
  return (
    <NumberInput
      field={field}
      value={value}
      edit={edit}
      onEdit={onEdit}
      label={label}
      note={note}
      disabled={disabled}
    />
  );
}

const BY_KIND: Readonly<Record<SettingsField["kind"], (props: KindProps) => ReactNode>> = {
  bool: BoolInput,
  choice: ChoiceInput,
  multi_choice: MultiChoiceInput,
  map: MapInput,
  list: ListInput,
  integer: NumberKindInput,
  number: NumberKindInput,
  text: TextInput,
};

/** One setting, as its kind calls for. */
export function FieldInput({ field, value, edit, onEdit, lockedBy }: FieldInputProps) {
  const current = edit === undefined ? value : edit;
  const disabled = lockedBy !== undefined;
  const note = lockedBy === undefined ? (field.note ?? undefined) : `Set by ${lockedBy}`;
  // Item dialogs shorten paths to the key, so special fields are told by their variable.
  if (field.env.startsWith("FENZBD_SCHEDULES__") && field.env.endsWith("__DAYS")) {
    return <DaysInput field={field} current={current} onEdit={onEdit} disabled={disabled} />;
  }
  if (field.env.startsWith("FENZBD_FEEDS__") && field.env.endsWith("__FILTERS")) {
    return <FiltersInput field={field} current={current} onEdit={onEdit} disabled={disabled} />;
  }
  const Kind = BY_KIND[field.kind];
  return (
    <Kind
      field={field}
      value={value}
      edit={edit}
      current={current}
      onEdit={onEdit}
      label={labelWithUnit(field)}
      note={note}
      disabled={disabled}
    />
  );
}
