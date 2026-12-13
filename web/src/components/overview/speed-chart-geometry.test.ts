import { describe, expect, it } from "vitest";
import { niceMax, padSpeed, stackSpeed } from "./speed-chart-geometry";

const MIB = 1024 * 1024;

describe(niceMax, () => {
  it("rounds up to four round ticks", () => {
    expect(niceMax(47)).toBe(80);
    expect(niceMax(60)).toBe(80);
    expect(niceMax(9)).toBe(10);
    expect(niceMax(0)).toBe(4);
  });
});

describe(stackSpeed, () => {
  it("stacks one area per server on top of the previous", () => {
    const chart = stackSpeed({
      interval_ms: 5000,
      servers: [
        { id: "a", display_name: "A" },
        { id: "b", display_name: "B" },
      ],
      samples: [
        { t: 0, bps: [30 * MIB, 10 * MIB] },
        { t: 5000, bps: [20 * MIB, 20 * MIB] },
      ],
    });

    expect(chart.areas).toHaveLength(2);
    expect(chart.peakMbps).toBe(40);
    expect(chart.nowMbps).toBe(40);
    expect(chart.max).toBe(40);
    // The top line reaches the top padding at the peak.
    expect(chart.top).toBe("M991.6,10.0 L1000.0,10.0");
    expect(chart.areas[1]).toContain("L1000.0,85.0");
  });

  it("handles an empty history", () => {
    const chart = stackSpeed({ interval_ms: 5000, servers: [{ id: "a", display_name: "A" }], samples: [] });

    expect(chart.areas).toStrictEqual([""]);
    expect(chart.top).toBe("");
  });
});

describe(padSpeed, () => {
  const history = {
    interval_ms: 5000,
    servers: [{ id: "a", display_name: "A" }],
    samples: [{ t: 100_000, bps: [MIB] }],
  };

  it("extends an idle history with zeros up to now", () => {
    expect(padSpeed(history, 112_000).samples).toStrictEqual([
      { t: 100_000, bps: [MIB] },
      { t: 105_000, bps: [0] },
      { t: 110_000, bps: [0] },
    ]);
  });

  it("leaves a fresh history alone", () => {
    expect(padSpeed(history, 103_000)).toBe(history);
  });
});
