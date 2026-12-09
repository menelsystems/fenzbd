import { type InputHTMLAttributes, type SelectHTMLAttributes, useId } from "react";

export const inputClass =
  "h-9 w-full rounded-md border border-line-strong bg-ground px-3 text-[13px] text-fg placeholder:text-muted/70";

const labelClass = "text-[11px] font-medium tracking-[.08em] text-muted uppercase";

type TextFieldProps = InputHTMLAttributes<HTMLInputElement> & { label: string };

export function TextField({ label, className = "", ...rest }: TextFieldProps) {
  const id = useId();
  return (
    <div className={`flex flex-col gap-1.5 ${className}`}>
      <label htmlFor={id} className={labelClass}>
        {label}
      </label>
      <input id={id} className={inputClass} {...rest} />
    </div>
  );
}

export type Option = { value: string; label: string };

type SelectFieldProps = SelectHTMLAttributes<HTMLSelectElement> & { label: string; options: Option[] };

export function SelectField({ label, options, className = "", ...rest }: SelectFieldProps) {
  const id = useId();
  return (
    <div className={`flex flex-col gap-1.5 ${className}`}>
      <label htmlFor={id} className={labelClass}>
        {label}
      </label>
      <select id={id} className={inputClass} {...rest}>
        {options.map((option) => (
          <option key={option.value} value={option.value}>
            {option.label}
          </option>
        ))}
      </select>
    </div>
  );
}

type CheckFieldProps = InputHTMLAttributes<HTMLInputElement> & { label: string };

export function CheckField({ label, className = "", ...rest }: CheckFieldProps) {
  return (
    <label className={`flex min-h-9 cursor-pointer items-center gap-2.5 text-[13px] ${className}`}>
      <input type="checkbox" className="size-4 accent-primary" {...rest} />
      {label}
    </label>
  );
}
