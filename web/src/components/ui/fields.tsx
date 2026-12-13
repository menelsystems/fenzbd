import { Field } from "@base-ui/react/field";
import { Input } from "@base-ui/react/input";
import { Select } from "@base-ui/react/select";
import type { ChangeEvent } from "react";
import { Checkbox } from "./Checkbox";
import type { CheckboxProps } from "./Checkbox";
import { ChevronIcon } from "./icons";
import { inputClass, labelClass, optionClass, popupClass } from "./styles";
import { playDismiss } from "~/lib/sound";

type TextFieldProps = {
  label: string;
  name?: string;
  type?: "text" | "password" | "number" | "url" | "time" | "email";
  value?: string;
  defaultValue?: string | number;
  onChange?: (event: ChangeEvent<HTMLInputElement>) => void;
  placeholder?: string | undefined;
  autoComplete?: string;
  spellCheck?: boolean;
  min?: number;
  required?: boolean;
  /** A short line under the input. */
  note?: string | undefined;
  disabled?: boolean | undefined;
  className?: string;
};

const noteClass = "m-0 text-caption text-muted";

/** A note with `code` spans. */
export function Note({ text }: { text: string }) {
  const parts = text.split("`");
  return (
    <>
      {parts.map((part, index) =>
        index % 2 === 1 ? (
          // oxlint-disable-next-line react/no-array-index-key -- the parts of one string, in order
          <code key={index} className="mono rounded-[3px] bg-raised px-1 text-[0.95em] text-fg">
            {part}
          </code>
        ) : (
          part
        ),
      )}
    </>
  );
}

export function TextField({ label, className = "", onChange, note, disabled = false, ...input }: TextFieldProps) {
  return (
    <Field.Root disabled={disabled} className={`flex flex-col gap-1.5 ${className}`}>
      <Field.Label className={labelClass}>{label}</Field.Label>
      <Input
        name={input.name}
        type={input.type}
        value={input.value}
        defaultValue={input.defaultValue}
        onChange={onChange}
        placeholder={input.placeholder}
        autoComplete={input.autoComplete}
        spellCheck={input.spellCheck}
        min={input.min}
        required={input.required}
        data-cuelume-type=""
        className={`${inputClass} disabled:cursor-not-allowed disabled:opacity-60`}
      />
      {note ? (
        <Field.Description className={noteClass}>
          <Note text={note} />
        </Field.Description>
      ) : null}
    </Field.Root>
  );
}

export type Option = { value: string; label: string };

type SelectFieldProps = {
  label: string;
  options: readonly Option[];
  name?: string;
  value?: string;
  defaultValue?: string;
  onValueChange?: (value: string) => void;
  /** A short line under the control. */
  note?: string | undefined;
  disabled?: boolean | undefined;
  className?: string;
};

export function SelectField({
  label,
  options,
  name,
  value,
  defaultValue,
  onValueChange,
  note,
  disabled = false,
  className = "",
}: SelectFieldProps) {
  return (
    <div className={`flex flex-col gap-1.5 ${className}`}>
      <Select.Root
        items={options}
        name={name}
        value={value}
        defaultValue={defaultValue}
        disabled={disabled}
        onValueChange={(next: string | null) => {
          if (next !== null) {
            onValueChange?.(next);
          }
        }}
        onOpenChange={(open, details) => {
          playDismiss(open, details.reason, "subtle");
        }}
      >
        <Select.Label className={labelClass}>{label}</Select.Label>
        <Select.Trigger
          data-cuelume-open=""
          data-cuelume-emphasis="subtle"
          className={`${inputClass} flex cursor-pointer items-center justify-between gap-2 text-left data-[disabled]:cursor-not-allowed data-[disabled]:opacity-60`}
        >
          <Select.Value className="truncate" />
          <Select.Icon className="text-muted">
            <ChevronIcon />
          </Select.Icon>
        </Select.Trigger>
        <Select.Portal>
          <Select.Positioner sideOffset={4} alignItemWithTrigger={false} className="z-50 outline-none">
            <Select.Popup className={popupClass}>
              <Select.List>
                {options.map((option) => (
                  <Select.Item key={option.value} value={option.value} data-cuelume-select="" className={optionClass}>
                    <Select.ItemIndicator className="w-3 text-primary">•</Select.ItemIndicator>
                    <Select.ItemText>{option.label}</Select.ItemText>
                  </Select.Item>
                ))}
              </Select.List>
            </Select.Popup>
          </Select.Positioner>
        </Select.Portal>
      </Select.Root>
      {note ? (
        <p className={noteClass}>
          <Note text={note} />
        </p>
      ) : null}
    </div>
  );
}

type CheckFieldProps = Omit<CheckboxProps, "aria-label"> & {
  label: string;
  /** A short line under the label. */
  note?: string | undefined;
  className?: string;
};

export function CheckField({
  label,
  note,
  className = "",
  name,
  value,
  checked,
  disabled,
  onCheckedChange,
}: CheckFieldProps) {
  return (
    // oxlint-disable-next-line jsx-a11y/label-has-associated-control -- Base UI's Checkbox renders the control inside
    <label
      className={`flex min-h-9 items-start gap-2.5 py-1.5 text-body ${disabled ? "cursor-not-allowed opacity-60" : "cursor-pointer"} ${className}`}
    >
      <span className="mt-0.5 flex">
        <Checkbox name={name} value={value} checked={checked} disabled={disabled} onCheckedChange={onCheckedChange} />
      </span>
      <span className="flex flex-col gap-0.5">
        {label}
        {note ? (
          <span className={noteClass}>
            <Note text={note} />
          </span>
        ) : null}
      </span>
    </label>
  );
}
