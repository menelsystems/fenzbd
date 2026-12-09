import { describe, expect, it } from "vitest";
import {
  categoryLabel,
  formatAgo,
  formatBytes,
  formatDuration,
  formatMbps,
  formatPercent,
  parseTimeLeft,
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

  it("parses SABnzbd time left", () => {
    expect(parseTimeLeft("0:05:12")).toBe(312);
    expect(parseTimeLeft("1:02:03:04")).toBe(93_784);
    expect(parseTimeLeft("bad")).toBe(0);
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
