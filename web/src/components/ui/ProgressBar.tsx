import { Progress } from "@base-ui/react/progress";
import type { CSSProperties } from "react";

type ProgressBarProps = {
  value: number;
  label: string;
  color?: string;
  height?: number;
};

/** Thin bar for a 0..1 fraction, coloured through `--bar`. */
export function ProgressBar({ value, label, color = "var(--color-fg)", height = 4 }: ProgressBarProps) {
  const fraction = Math.min(1, Math.max(0, value));
  const style = { "--bar": color, height } as CSSProperties;
  return (
    <div style={style}>
      <Progress.Root aria-label={label} value={fraction} max={1} className="h-full">
        <Progress.Track className="h-full overflow-hidden rounded-full bg-track">
          <Progress.Indicator className="h-full bg-(--bar) transition-[width] duration-500" />
        </Progress.Track>
      </Progress.Root>
    </div>
  );
}
