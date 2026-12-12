import type { QueryClient } from "@tanstack/react-query";
import { authHeaders } from "./client";
import { keys } from "./queries";
import { runtime } from "./runtime";
import { isLive, setLiveFlag } from "./live-state";
import { parseSse } from "./sse";
import type { SseEvent } from "./sse";
import type { ArticleMap, Overview } from "./types";

/*
 * Live updates from `GET /api/v1/events`. While the stream is up, queries stop polling: the
 * overview and the current job's article map arrive in the stream, and `queue` / `history`
 * events invalidate the queries for those. When
 * it is down, queries fall back to slow polling (`pollWhenOffline` in `live-state.ts`).
 *
 * `fetch` streaming rather than `EventSource`, so the stream sends the same auth headers as
 * every other call (EventSource cannot set headers).
 */

const RETRY_MIN_MS = 1000;
const RETRY_MAX_MS = 30_000;

function handle(client: QueryClient, event: SseEvent): void {
  if (event.event === "overview") {
    client.setQueryData<Overview>(keys.overview(), JSON.parse(event.data) as Overview);
  } else if (event.event === "articles") {
    const map = JSON.parse(event.data) as ArticleMap;
    client.setQueryData<ArticleMap>(keys.articles(map.id), map);
  } else if (event.event === "queue") {
    void client.invalidateQueries({ queryKey: keys.queue() });
    // Other jobs' maps and files change with the queue.
    void client.invalidateQueries({ queryKey: [...keys.all, "articles"] });
    void client.invalidateQueries({ queryKey: [...keys.all, "files"] });
  } else if (event.event === "history") {
    void client.invalidateQueries({ queryKey: keys.history() });
  }
}

function setLive(client: QueryClient, next: boolean): void {
  if (isLive() === next) {
    return;
  }
  setLiveFlag(next);
  // Re-evaluates every query's `refetchInterval`: polling stops or resumes.
  void client.invalidateQueries({ queryKey: keys.all });
}

async function readStream(client: QueryClient, signal: AbortSignal): Promise<void> {
  const response = await fetch(`${runtime().base}/api/v1/events`, {
    headers: { Accept: "text/event-stream", ...authHeaders() },
    cache: "no-store",
    signal,
  });
  if (!response.ok || !response.body) {
    throw new Error(`events: HTTP ${response.status}`);
  }
  const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
  let buffer = "";
  for (;;) {
    // oxlint-disable-next-line no-await-in-loop -- a stream is read chunk by chunk
    const { value, done } = await reader.read();
    if (done) {
      return;
    }
    setLive(client, true);
    const parsed = parseSse(buffer + value);
    buffer = parsed.rest;
    for (const event of parsed.events) {
      handle(client, event);
    }
  }
}

function wait(ms: number, signal: AbortSignal): Promise<void> {
  // oxlint-disable-next-line promise/avoid-new -- a cancellable timer has no promise API in browsers
  return new Promise((resolve) => {
    const timer = setTimeout(resolve, ms);
    signal.addEventListener("abort", () => {
      clearTimeout(timer);
      resolve();
    });
  });
}

/** Keeps the event stream connected until `signal` aborts, retrying with backoff. */
export async function runLiveUpdates(client: QueryClient, signal: AbortSignal): Promise<void> {
  let delay = RETRY_MIN_MS;
  while (!signal.aborted) {
    try {
      // oxlint-disable-next-line no-await-in-loop -- one connection at a time
      await readStream(client, signal);
      delay = RETRY_MIN_MS;
    } catch {
      // Unreachable server or auth failure: poll until the next attempt.
    }
    setLive(client, false);
    // oxlint-disable-next-line no-await-in-loop -- backoff between attempts
    await wait(delay, signal);
    delay = Math.min(delay * 2, RETRY_MAX_MS);
  }
}
