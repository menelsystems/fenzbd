import { describe, expect, it } from "vitest";
import { nextIndex } from "./menu-keys";

describe(nextIndex, () => {
  it("starts ArrowDown at the first item and ArrowUp at the last", () => {
    expect(nextIndex("ArrowDown", -1, 4)).toBe(0);
    expect(nextIndex("ArrowUp", -1, 4)).toBe(3);
  });

  it("wraps and jumps", () => {
    expect(nextIndex("ArrowDown", 3, 4)).toBe(0);
    expect(nextIndex("ArrowUp", 0, 4)).toBe(3);
    expect(nextIndex("Home", 2, 4)).toBe(0);
    expect(nextIndex("End", 0, 4)).toBe(3);
    expect(nextIndex("Enter", 0, 4)).toBeNull();
  });
});
