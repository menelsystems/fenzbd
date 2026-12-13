export type ButtonVariant = "default" | "primary" | "ghost" | "danger";
export type ButtonSize = "md" | "sm";

const VARIANTS: Record<ButtonVariant, string> = {
  default: "border-line-strong bg-surface text-fg hover:bg-hover",
  primary: "border-fg bg-fg text-ground hover:bg-dim",
  ghost: "border-transparent bg-transparent text-muted hover:bg-hover hover:text-fg",
  danger: "border-line-strong bg-surface text-bad hover:bg-hover",
};

const SIZES: Record<ButtonSize, string> = {
  md: "h-9 gap-2 px-3.5 text-body",
  sm: "h-8 gap-1.5 px-2.5 text-meta",
};

export const buttonClass = (variant: ButtonVariant = "default", size: ButtonSize = "md") =>
  `inline-flex shrink-0 cursor-pointer items-center justify-center rounded-md border font-medium whitespace-nowrap transition-[color,background-color,border-color,scale] duration-150 ease-out enabled:active:scale-[0.96] disabled:cursor-not-allowed disabled:opacity-50 ${VARIANTS[variant]} ${SIZES[size]}`;
