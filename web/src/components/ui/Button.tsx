import { Button as Base } from "@base-ui/react/button";
import type { Emphasis } from "cuelume";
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
  /** The click sound. Defaults to `toggle` for a pressed-state button, else `tap`. */
  cue?: ButtonCue;
  className?: string;
  children: ReactNode;
};

export type ButtonCue = "tap" | "toggle" | "open" | "close" | "navigate";

const EMPHASIS: Record<ButtonVariant, Emphasis | undefined> = {
  default: undefined,
  primary: undefined,
  ghost: "subtle",
  danger: "strong",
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
  cue,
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
      data-cuelume-tap={cue ?? (ariaPressed === undefined ? "tap" : "toggle")}
      data-cuelume-emphasis={EMPHASIS[variant]}
      className={`${buttonClass(variant, size)} ${className}`}
    >
      {children}
    </Base>
  );
}
