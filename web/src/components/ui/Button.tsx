import { Button as Base } from "@base-ui/react/button";
import type { MouseEventHandler, ReactNode } from "react";
import { buttonClass } from "./button-class";
import type { ButtonSize, ButtonVariant } from "./button-class";

type ButtonProps = {
  variant?: ButtonVariant;
  size?: ButtonSize;
  type?: "button" | "submit";
  form?: string;
  disabled?: boolean;
  onClick?: MouseEventHandler<HTMLElement>;
  "aria-label"?: string;
  "aria-pressed"?: boolean;
  className?: string;
  children: ReactNode;
};

export function Button({
  variant = "default",
  size = "md",
  type = "button",
  form,
  disabled,
  onClick,
  "aria-label": ariaLabel,
  "aria-pressed": ariaPressed,
  className = "",
  children,
}: ButtonProps) {
  return (
    <Base
      // oxlint-disable-next-line react/button-has-type -- `type` is a typed prop defaulting to "button"
      type={type}
      form={form}
      disabled={disabled}
      onClick={onClick}
      aria-label={ariaLabel}
      aria-pressed={ariaPressed}
      className={`${buttonClass(variant, size)} ${className}`}
    >
      {children}
    </Base>
  );
}
