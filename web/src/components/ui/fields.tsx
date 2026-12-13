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
  placeholder?: string;
  autoComplete?: string;
  spellCheck?: boolean;
  min?: number;
  required?: boolean;
  className?: string;
};

export function TextField({ label, className = "", onChange, ...input }: TextFieldProps) {
  return (
    <Field.Root className={`flex flex-col gap-1.5 ${className}`}>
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
        className={inputClass}
      />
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
  className?: string;
};

export function SelectField({
  label,
  options,
  name,
  value,
  defaultValue,
  onValueChange,
  className = "",
}: SelectFieldProps) {
  return (
    <div className={`flex flex-col gap-1.5 ${className}`}>
      <Select.Root
        items={options}
        name={name}
        value={value}
        defaultValue={defaultValue}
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
          className={`${inputClass} flex cursor-pointer items-center justify-between gap-2 text-left`}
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
    </div>
  );
}

type CheckFieldProps = Omit<CheckboxProps, "aria-label"> & { label: string; className?: string };

export function CheckField({ label, className = "", name, value, checked, onCheckedChange }: CheckFieldProps) {
  return (
    // oxlint-disable-next-line jsx-a11y/label-has-associated-control -- Base UI's Checkbox renders the control inside
    <label className={`flex min-h-9 cursor-pointer items-center gap-2.5 text-body ${className}`}>
      <Checkbox name={name} value={value} checked={checked} onCheckedChange={onCheckedChange} />
      {label}
    </label>
  );
}
