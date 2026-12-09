import type { SpeedHistory } from "~/api/types";

export const CHART_WIDTH = 1000;
export const CHART_HEIGHT = 160;
const TOP_PAD = 10;
const MIB = 1024 * 1024;
const NICE_STEPS = [1, 2, 2.5, 5, 10] as const;
export const TICKS = 4;

/** Rounds `value` (MB/s) up to a value divisible into `TICKS` round steps. */
export function niceMax(value: number): number {
  if (value <= 0) {
    return TICKS;
  }
  const rawStep = value / TICKS;
  const magnitude = 10 ** Math.floor(Math.log10(rawStep));
  const step = NICE_STEPS.find((candidate) => candidate * magnitude >= rawStep) ?? 10;
  return step * magnitude * TICKS;
}

export type StackedChart = {
  /** One closed area path per server, bottom-most first. */
  areas: string[];
  /** Polyline along the total. */
  top: string;
  /** Axis maximum in MB/s. */
  max: number;
  peakMbps: number;
  nowMbps: number;
};

const fmt = (value: number) => value.toFixed(1);

/** Lays out a stacked area chart of per-server speed in a 1000×160 box. */
export function stackSpeed(history: SpeedHistory): StackedChart {
  const { samples } = history;
  const seriesCount = history.servers.length;
  const totals = samples.map((sample) => sample.bps.reduce((sum, bps) => sum + bps, 0) / MIB);
  const peakMbps = Math.max(0, ...totals);
  const max = niceMax(peakMbps);
  const lastIndex = Math.max(1, samples.length - 1);
  const x = (index: number) => fmt((index / lastIndex) * CHART_WIDTH);
  const y = (mbps: number) => fmt(CHART_HEIGHT - (mbps / max) * (CHART_HEIGHT - TOP_PAD));

  // cumulative[s][i] = MB/s of servers 0..s at sample i
  const cumulative: number[][] = [];
  let below: number[] = samples.map(() => 0);
  for (let series = 0; series < seriesCount; series += 1) {
    const level = samples.map((sample, index) => (below[index] ?? 0) + (sample.bps[series] ?? 0) / MIB);
    cumulative.push(level);
    below = level;
  }

  const areas = cumulative.map((level, series) => {
    const lower = cumulative[series - 1] ?? samples.map(() => 0);
    const upperPath = level.map((value, index) => `${index === 0 ? "M" : "L"}${x(index)},${y(value)}`).join(" ");
    const lowerPath = lower
      .map((value, index) => ({ value, index }))
      .toReversed()
      .map(({ value, index }) => `L${x(index)},${y(value)}`)
      .join(" ");
    return samples.length > 0 ? `${upperPath} ${lowerPath} Z` : "";
  });
  const top = totals.map((value, index) => `${index === 0 ? "M" : "L"}${x(index)},${y(value)}`).join(" ");
  return { areas, top, max, peakMbps, nowMbps: totals.at(-1) ?? 0 };
}
