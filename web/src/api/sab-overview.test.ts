import { describe, expect, it } from "vitest";
import { buildOverview, parseUnits } from "./sab-overview";
import { history, historySlots, queue, queueSlots } from "~/mocks/fixtures";

describe("parseUnits", () => {
  it("reads to_units strings", () => {
    expect(parseUnits("1.5 M")).toBe(1.5 * 1024 * 1024);
    expect(parseUnits("0")).toBe(0);
    expect(parseUnits("312 G")).toBe(312 * 1024 ** 3);
  });
});

describe("buildOverview", () => {
  it("derives the dashboard from queue and history", () => {
    const now = Date.now();
    const overview = buildOverview(queue(queueSlots(), false), history(historySlots(now)), null, now);
    expect(overview.current_job?.name).toBe("Saltmarsh.S01E04.1080p.WEB.h264-KESTREL");
    expect(overview.pipeline.downloading).toHaveLength(1);
    expect(overview.pipeline.queued).toHaveLength(3);
    expect(overview.pipeline.queued_total).toBe(5);
    expect(overview.recent).toHaveLength(5);
    expect(overview.recent[2]?.status).toBe("Failed");
    expect(overview.speed_bps).toBeCloseTo(47.7 * 1024 * 1024);
    expect(overview.speed_history.samples.length).toBeGreaterThan(0);
  });
});
