import { describe, expect, it } from "vitest";
import { parseSse } from "./sse";

describe(parseSse, () => {
  it("splits complete events and keeps the rest", () => {
    const { events, rest } = parseSse(
      'event: overview\ndata: {"a":1}\n\n: keep-alive\n\nevent: queue\ndata: {}\n\nevent: hist',
    );

    expect(events).toStrictEqual([
      { event: "overview", data: '{"a":1}' },
      { event: "queue", data: "{}" },
    ]);
    expect(rest).toBe("event: hist");
  });

  it("joins multi-line data and accepts CRLF", () => {
    expect(parseSse("data: a\r\ndata: b\r\n\r\n").events).toStrictEqual([{ event: "message", data: "a\nb" }]);
  });
});
