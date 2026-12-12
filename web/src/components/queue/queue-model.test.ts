import { describe, expect, it } from "vitest";
import { dropIndex, stepIndex } from "./queue-model";
import { applyJobAction } from "~/api/mutations";
import { queueJobs, queuePage } from "~/mocks/fixtures";

const { items: slots } = queuePage(queueJobs());
const id = (index: number) => slots[index]?.id ?? "";

describe(dropIndex, () => {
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

describe(stepIndex, () => {
  it("steps within the page", () => {
    expect(stepIndex(slots, id(2), -1)).toBe(1);
    expect(stepIndex(slots, id(0), -1)).toBeNull();
  });
});

describe(applyJobAction, () => {
  const base = queuePage(queueJobs());

  it("reorders optimistically", () => {
    const next = applyJobAction(base, { kind: "move", ids: [id(3)], to: 0 });

    expect(next.items[0]?.id).toBe(id(3));
  });

  it("removes deleted jobs", () => {
    const next = applyJobAction(base, { kind: "delete", ids: [id(0), id(1)], deleteFiles: false });

    expect(next.items).toHaveLength(base.items.length - 2);
  });

  it("pauses and sets priority", () => {
    const paused = applyJobAction(base, { kind: "pause", ids: [id(0)] });

    expect(paused.items[0]?.state).toBe("paused");

    const high = applyJobAction(base, { kind: "priority", ids: [id(0)], priority: "force" });

    expect(high.items[0]?.priority).toBe("force");
  });
});
