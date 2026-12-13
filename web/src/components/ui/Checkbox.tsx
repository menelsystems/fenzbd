import { Checkbox as Base } from "@base-ui/react/checkbox";
import { CheckIcon } from "./icons";

export type CheckboxProps = {
  name?: string | undefined;
  value?: string | undefined;
  checked?: boolean | undefined;
  indeterminate?: boolean | undefined;
  disabled?: boolean | undefined;
  onCheckedChange?: ((checked: boolean) => void) | undefined;
  "aria-label"?: string | undefined;
};

export function Checkbox({
  name,
  value,
  checked,
  indeterminate = false,
  disabled = false,
  onCheckedChange,
  "aria-label": ariaLabel,
}: CheckboxProps) {
  return (
    <Base.Root
      name={name}
      value={value}
      checked={checked}
      indeterminate={indeterminate}
      disabled={disabled}
      onCheckedChange={(next) => {
        onCheckedChange?.(next);
      }}
      aria-label={ariaLabel}
      data-cuelume-toggle=""
      className="relative grid size-4 shrink-0 cursor-pointer data-disabled:cursor-not-allowed after:absolute after:-inset-[5px] after:content-[''] place-items-center rounded-[4px] border border-line-strong bg-ground text-ground data-checked:border-primary data-checked:bg-primary data-indeterminate:border-primary data-indeterminate:bg-primary"
    >
      <Base.Indicator className="grid place-items-center">
        {indeterminate ? <span className="h-0.5 w-2 rounded-full bg-current" /> : <CheckIcon size={11} />}
      </Base.Indicator>
    </Base.Root>
  );
}
