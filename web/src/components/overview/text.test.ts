import { describe, expect, it } from "vitest";
import { cardDetail, landedIn, penaltyText, terseDetail } from "./text";
import { overview } from "~/mocks/fixtures";

const NOW = 1_800_000_000_000;
const data = overview(NOW);

function defined<Value>(value: Value | undefined): Value {
  if (value === undefined) {
    throw new Error("fixture missing");
  }
  return value;
}

const fjord = defined(data.pipeline.queued[0]);
const saltmarsh = defined(data.pipeline.queued[1]);
const penalised = defined(data.servers.at(-1));

describe(cardDetail, () => {
  it("describes queued jobs by category, size and state", () => {
    expect(cardDetail(fjord, "queued", NOW)).toBe("movies · 18.6 GB · High");
    expect(cardDetail(saltmarsh, "queued", NOW)).toBe("tv · 2.28 GB · waits 41m 00s");
  });

  it("marks paused jobs", () => {
    expect(cardDetail({ ...fjord, paused: true }, "queued", NOW)).toBe("movies · 18.6 GB · paused");
  });
});

describe(terseDetail, () => {
  it("turns a raw action line into a fragment", () => {
    expect(terseDetail("Repairing...  ")).toBe("repairing");
    expect(terseDetail("Unpacking: a very long archive name that goes on and on.rar")).toHaveLength(40);
  });
});

describe(penaltyText, () => {
  it("states the reason and the retry time", () => {
    expect(penaltyText(penalised, NOW)).toBe("481 too many connections — retry in 6m 00s");
  });
});

describe(landedIn, () => {
  it("shows the folder of a single-file job", () => {
    expect(landedIn("tv/Show.S01E01/show.s01e01.mkv")).toBe("tv/Show.S01E01/");
    expect(landedIn("tv/Saltmarsh/Season 1/")).toBe("tv/Saltmarsh/Season 1/");
    expect(landedIn("tv/Show.S01E01.720p")).toBe("tv/Show.S01E01.720p");
  });
});
