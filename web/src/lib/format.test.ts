import { describe, expect, it } from "vitest";
import {
  categoryLabel,
  formatAgo,
  formatBytes,
  formatDuration,
  formatMbps,
  formatPercent,
  parseSpeedLimit,
} from "./format";

describe(formatBytes, () => {
  it("keeps three significant digits", () => {
    expect(formatBytes(0)).toBe("0 B");
    expect(formatBytes(612 * 1024 * 1024)).toBe("612 MB");
    expect(formatBytes(2.31 * 1024 ** 3)).toBe("2.31 GB");
    expect(formatBytes(23.4 * 1024 ** 3)).toBe("23.4 GB");
  });
});

describe("durations", () => {
  it("formats compactly", () => {
    expect(formatDuration(486)).toBe("8m 06s");
    expect(formatDuration(45)).toBe("45s");
    expect(formatDuration(4320)).toBe("1h 12m");
    expect(formatDuration(null)).toBe("—");
  });

  it("describes age", () => {
    expect(formatAgo(0, 4 * 60_000)).toBe("4 min ago");
    expect(formatAgo(0, 3 * 3_600_000)).toBe("3 h ago");
  });
});

describe("numbers", () => {
  it("formats speed and percent", () => {
    expect(formatMbps(47.7 * 1024 * 1024)).toBe("47.7");
    expect(formatPercent(0.007)).toBe("0.7%");
    expect(formatPercent(0.25)).toBe("25%");
  });

  it("names the default category", () => {
    expect(categoryLabel("*")).toBe("default");
    expect(categoryLabel("tv")).toBe("tv");
  });
});

describe(parseSpeedLimit, () => {
  it("reads sizes and percentages", () => {
    expect(parseSpeedLimit("2M")).toStrictEqual({ bps: 2 * 1024 * 1024 });
    expect(parseSpeedLimit("500k")).toStrictEqual({ bps: 500 * 1024 });
    expect(parseSpeedLimit("1.5 GB/s")).toStrictEqual({ bps: 1.5 * 1024 * 1024 * 1024 });
    expect(parseSpeedLimit("50%")).toStrictEqual({ percent: 50 });
    expect(parseSpeedLimit("50")).toStrictEqual({ percent: 50 });
  });

  it("rejects what it cannot read", () => {
    expect(parseSpeedLimit("fast")).toBeNull();
    expect(parseSpeedLimit("150%")).toBeNull();
    expect(parseSpeedLimit("5000")).toBeNull();
    expect(parseSpeedLimit("0")).toBeNull();
  });
});
