import { describe, expect, it } from "vitest";
import { dropIndex, stepIndex } from "./queue-model";
import { applyJobAction } from "~/api/mutations";
import { queue, queueSlots } from "~/mocks/fixtures";

const slots = queue(queueSlots(), false).slots;
const id = (index: number) => slots[index]?.nzo_id ?? "";

describe("dropIndex", () => {
  it("moves down past the target", () => {
    expect(dropIndex(slots, id(0), id(2), true)).toBe(2);
    expect(dropIndex(slots, id(0), id(2), false)).toBe(1);
  });

  it("moves up before the target", () => {
    expect(dropIndex(slots, id(4), id(1), false)).toBe(1);
  });

  it("ignores drops that change nothing", () => {
    expect(dropIndex(slots, id(1), id(2), false)).toBeNull();
    expect(dropIndex(slots, id(1), id(1), true)).toBeNull();
  });
});

describe("stepIndex", () => {
  it("steps within the page", () => {
    expect(stepIndex(slots, id(2), -1)).toBe(1);
    expect(stepIndex(slots, id(0), -1)).toBeNull();
  });
});

describe("applyJobAction", () => {
  const base = queue(queueSlots(), false);

  it("reorders optimistically", () => {
    const next = applyJobAction(base, { kind: "move", ids: [id(3)], to: 0 });
    expect(next.slots[0]?.nzo_id).toBe(id(3));
  });

  it("removes deleted jobs", () => {
    const next = applyJobAction(base, { kind: "delete", ids: [id(0), id(1)], deleteFiles: false });
    expect(next.slots).toHaveLength(base.slots.length - 2);
  });

  it("pauses and sets priority by name", () => {
    const paused = applyJobAction(base, { kind: "pause", ids: [id(0)] });
    expect(paused.slots[0]?.status).toBe("Paused");
    const high = applyJobAction(base, { kind: "priority", ids: [id(0)], priority: 2 });
    expect(high.slots[0]?.priority).toBe("Force");
  });
});
