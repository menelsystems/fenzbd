type ProgressBarProps = {
  value: number;
  label: string;
  color?: string;
  height?: number;
};

/** Thin bar for a 0..1 fraction. */
export function ProgressBar({ value, label, color = "var(--color-fg)", height = 4 }: ProgressBarProps) {
  const pct = Math.round(Math.min(1, Math.max(0, value)) * 100);
  return (
    <div
      role="progressbar"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={pct}
      className="overflow-hidden rounded-full bg-track"
      style={{ height }}
    >
      <div className="h-full transition-[width] duration-500" style={{ width: `${pct}%`, background: color }} />
    </div>
  );
}
