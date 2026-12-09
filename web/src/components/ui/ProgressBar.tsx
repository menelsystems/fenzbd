import type { CSSProperties } from "react";

type ProgressBarProps = {
  value: number;
  label: string;
  color?: string;
  height?: number;
};

/** Thin native `<progress>` for a 0..1 fraction, coloured through `--bar`. */
export function ProgressBar({ value, label, color = "var(--color-fg)", height = 4 }: ProgressBarProps) {
  const fraction = Math.min(1, Math.max(0, value));
  const style = { "--bar": color, height } as CSSProperties;
  return (
    <progress
      aria-label={label}
      max={1}
      value={fraction}
      style={style}
      className="block w-full appearance-none overflow-hidden rounded-full border-0 bg-track [&::-moz-progress-bar]:bg-(--bar) [&::-webkit-progress-bar]:bg-track [&::-webkit-progress-value]:bg-(--bar) [&::-webkit-progress-value]:transition-[width] [&::-webkit-progress-value]:duration-500"
    />
  );
}
