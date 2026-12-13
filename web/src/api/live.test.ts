import { QueryClient } from "@tanstack/react-query";
import { HttpResponse, http } from "msw";
import { describe, expect, it } from "vitest";
import { server } from "~/mocks/node";
import { runLiveUpdates } from "./live";
import { isLive } from "./live-state";
import { keys } from "./queries";

const encoder = new TextEncoder();

/** An open event stream sending `first` now and `later` after 100 ms. */
function sse(first: string, later = ""): HttpResponse<ReadableStream> {
  const body = new ReadableStream({
    start(controller) {
      controller.enqueue(encoder.encode(first));
      setTimeout(() => {
        controller.enqueue(encoder.encode(later));
      }, 100);
    },
  });
  return new HttpResponse(body, { headers: { "content-type": "text/event-stream" } });
}

async function until(check: () => boolean): Promise<void> {
  for (let tries = 0; tries < 100 && !check(); tries += 1) {
    // oxlint-disable-next-line no-await-in-loop, promise/avoid-new -- polling a condition in a test
    await new Promise((resolve) => {
      setTimeout(resolve, 10);
    });
  }
}

describe(runLiveUpdates, () => {
  it("applies the overview and leaves the current job's map alone on a structural change", async () => {
    server.use(
      http.get("*/api/v1/events", () =>
        sse('event: overview\ndata: {"current_job":{"id":"a"}}\n\n', 'event: queue\ndata: {"structural":true}\n\n'),
      ),
    );
    const client = new QueryClient();
    const controller = new AbortController();
    const run = runLiveUpdates(client, controller.signal);
    // Connecting refetches everything once; seed fresh data after that.
    await until(() => client.getQueryData(keys.overview()) !== undefined);
    client.setQueryData(keys.articles("a"), { id: "a" });
    client.setQueryData(keys.articles("b"), { id: "b" });
    client.setQueryData(keys.files("b"), []);

    await until(() => client.getQueryState(keys.files("b"))?.isInvalidated === true);

    expect({
      live: isLive(),
      overview: client.getQueryData(keys.overview()),
      currentMapStale: client.getQueryState(keys.articles("a"))?.isInvalidated,
      otherMapStale: client.getQueryState(keys.articles("b"))?.isInvalidated,
    }).toStrictEqual({
      live: true,
      overview: { current_job: { id: "a" } },
      currentMapStale: false,
      otherMapStale: true,
    });

    controller.abort();
    await run;

    expect({ live: isLive() }).toStrictEqual({ live: false });
  });

  it("stays offline when the response isn't an event stream", async () => {
    server.use(http.get("*/api/v1/events", () => HttpResponse.html("<html></html>")));
    const client = new QueryClient();
    const controller = new AbortController();
    const run = runLiveUpdates(client, controller.signal);

    await until(() => false);

    expect({ live: isLive() }).toStrictEqual({ live: false });

    controller.abort();
    await run;
  });
});
