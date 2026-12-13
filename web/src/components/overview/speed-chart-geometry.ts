import type { SpeedHistory } from "~/api/types";

export const CHART_WIDTH = 1000;
export const CHART_HEIGHT = 160;
export const TOP_PAD = 10;
const MIB = 1024 * 1024;
// oxlint-disable-next-line no-magic-numbers -- the preset values are the data
const NICE_STEPS = [1, 2, 2.5, 5, 10] as const;
const DECIMAL = 10;
export const TICKS = 4;
/** The window the chart spans, in samples (10 minutes at 5 s). */
export const WINDOW_SAMPLES = 120;

/**
 * `history` extended with zero samples up to `now`. The server only sends samples while
 * something downloads, so an idle chart would otherwise stop at the last transfer.
 */
export function padSpeed(history: SpeedHistory, now: number): SpeedHistory {
  const step = history.interval_ms;
  const last = history.samples.at(-1);
  if (!last || step <= 0 || now - last.t < step) {
    return history;
  }
  const window = step * (WINDOW_SAMPLES - 1);
  const zeros = history.servers.map(() => 0);
  const padded = history.samples.filter((sample) => sample.t >= now - window);
  for (let time = Math.max(last.t + step, now - window); time <= now; time += step) {
    padded.push({ t: time, bps: zeros });
  }
  return { ...history, samples: padded };
}

/** Rounds `value` (MB/s) up to a value divisible into `TICKS` round steps. */
export function niceMax(value: number): number {
  if (value <= 0) {
    return TICKS;
  }
  const rawStep = value / TICKS;
  const magnitude = DECIMAL ** Math.floor(Math.log10(rawStep));
  const step = NICE_STEPS.find((candidate) => candidate * magnitude >= rawStep) ?? DECIMAL;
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
  // Samples sit at their time, newest at the right edge, so a short history fills from the right.
  const window = history.interval_ms * (WINDOW_SAMPLES - 1);
  const newest = samples.at(-1)?.t ?? 0;
  const x = (index: number) => fmt((1 - (newest - (samples[index]?.t ?? newest)) / window) * CHART_WIDTH);
  const y = (mbps: number) => fmt(CHART_HEIGHT - (mbps / max) * (CHART_HEIGHT - TOP_PAD));

  // Cumulative[s][i] = MB/s of servers 0..s at sample i
  const cumulative: number[][] = [];
  for (let series = 0; series < seriesCount; series += 1) {
    const below = cumulative[series - 1];
    cumulative.push(samples.map((sample, index) => (below?.[index] ?? 0) + (sample.bps[series] ?? 0) / MIB));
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
