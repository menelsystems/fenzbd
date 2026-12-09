import { describe, expect, it, vi } from "vitest";
import {
  MAX_HEIGHT,
  aggregateStates,
  decodeStates,
  describeState,
  drawGrid,
  hitTest,
  layoutGrid,
} from "./article-grid";

describe(decodeStates, () => {
  it("reads one byte per article", () => {
    const encoded = btoa(String.fromCodePoint(0, 1, 2, 3, 4, 5));

    expect([...decodeStates(encoded)]).toStrictEqual([0, 1, 2, 3, 4, 5]);
  });
});

describe(layoutGrid, () => {
  it("uses 9px squares for a normal job", () => {
    const layout = layoutGrid(1600, 1000);

    expect(layout).toMatchObject({ cell: 9, gap: 3, columns: 83 });
    expect(layout.height).toBeLessThanOrEqual(420);
  });

  it("groups articles per square when even 2px squares overflow", () => {
    const layout = layoutGrid(100_000, 200);

    expect(layout.per).toBeGreaterThan(1);
    expect(layout.height).toBeLessThanOrEqual(MAX_HEIGHT);
  });

  it("shrinks squares for 100k articles", () => {
    const layout = layoutGrid(100_000, 1100);

    expect(layout.cell).toBe(2);
    expect(layout.columns).toBe(550);
  });
});

describe(hitTest, () => {
  const layout = layoutGrid(100, 120);

  it("maps a point to an article index", () => {
    expect(hitTest(layout, 100, 1, 1)).toBe(0);
    expect(hitTest(layout, 100, 13, 13)).toBe(layout.columns + 1);
  });

  it("ignores gaps and the space after the last article", () => {
    expect(hitTest(layout, 100, 10.5, 1)).toBeNull();
    expect(hitTest(layout, 100, 1, 2000)).toBeNull();
  });
});

describe(drawGrid, () => {
  it("fills one square per article and outlines missing ones", () => {
    const ctx = {
      fillRect: vi.fn<() => void>(),
      strokeRect: vi.fn<() => void>(),
      fillStyle: "",
      strokeStyle: "",
      lineWidth: 0,
    };
    const palette = {
      waiting: "w",
      inFlight: "f",
      inFlightEdge: "e",
      missing: "m",
      doneUnknown: "d",
      server: (index: number) => `s${index}`,
    };
    drawGrid(ctx as unknown as CanvasRenderingContext2D, new Uint8Array([4, 5, 2, 1, 0]), layoutGrid(5, 200), palette);

    expect(ctx.fillRect).toHaveBeenCalledTimes(4);
    // Missing is an outline; in-flight is filled and edged.
    expect(ctx.strokeRect).toHaveBeenCalledTimes(2);
  });
});

const SERVER_NAMES = new Map([
  [0, "Provider A"],
  [1, "Provider B"],
]);

function name(index: number): string {
  return SERVER_NAMES.get(index) ?? "?";
}

describe(describeState, () => {
  it("names servers and states", () => {
    expect(describeState(5, name)).toBe("Provider B");
    expect(describeState(2, name)).toBe("missing");
  });
});

describe(aggregateStates, () => {
  it("keeps the most telling state of each group", () => {
    expect([...aggregateStates(new Uint8Array([4, 4, 2, 0, 1, 4, 0, 0]), 2)]).toStrictEqual([4, 2, 1, 0]);
  });
});
