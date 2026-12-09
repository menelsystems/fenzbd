import type { ButtonHTMLAttributes, ReactNode } from "react";

export type ButtonVariant = "default" | "primary" | "ghost" | "danger";
export type ButtonSize = "md" | "sm";

const VARIANTS: Record<ButtonVariant, string> = {
  default: "border-line-strong bg-surface text-fg hover:bg-hover",
  primary: "border-fg bg-fg text-ground hover:bg-dim",
  ghost: "border-transparent bg-transparent text-muted hover:bg-hover hover:text-fg",
  danger: "border-line-strong bg-surface text-bad hover:bg-hover",
};

const SIZES: Record<ButtonSize, string> = {
  md: "h-9 gap-2 px-3.5 text-[13px]",
  sm: "h-8 gap-1.5 px-2.5 text-[12.5px]",
};

export const buttonClass = (variant: ButtonVariant = "default", size: ButtonSize = "md") =>
  `inline-flex shrink-0 cursor-pointer items-center justify-center rounded-md border font-medium whitespace-nowrap transition-colors disabled:cursor-not-allowed disabled:opacity-50 ${VARIANTS[variant]} ${SIZES[size]}`;

type ButtonProps = ButtonHTMLAttributes<HTMLButtonElement> & {
  variant?: ButtonVariant;
  size?: ButtonSize;
  children: ReactNode;
};

export function Button({ variant = "default", size = "md", className = "", type = "button", children, ...rest }: ButtonProps) {
  return (
    // oxlint-disable-next-line react/button-has-type -- `type` is a typed prop defaulting to "button"
    <button type={type} className={`${buttonClass(variant, size)} ${className}`} {...rest}>
      {children}
    </button>
  );
}
