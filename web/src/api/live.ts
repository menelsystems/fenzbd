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
/** The server sends a keep-alive every 15 s; silence this long means the stream stalled. */
const STALL_MS = 35_000;

function handle(client: QueryClient, event: SseEvent): void {
  if (event.event === "overview") {
    client.setQueryData<Overview>(keys.overview(), JSON.parse(event.data) as Overview);
  } else if (event.event === "articles") {
    const map = JSON.parse(event.data) as ArticleMap;
    client.setQueryData<ArticleMap>(keys.articles(map.id), map);
  } else if (event.event === "queue") {
    void client.invalidateQueries({ queryKey: keys.queue() });
    if (event.data.includes('"structural":true')) {
      // Other jobs' maps and files change with the queue. The current job's map comes in
      // the stream, so it is left alone.
      const current = client.getQueryData<Overview>(keys.overview())?.current_job?.id;
      const skip = current === undefined ? undefined : keys.articles(current);
      void client.invalidateQueries({
        queryKey: [...keys.all, "articles"],
        predicate: (query) => skip === undefined || JSON.stringify(query.queryKey) !== JSON.stringify(skip),
      });
      void client.invalidateQueries({ queryKey: [...keys.all, "files"] });
    }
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

/**
 * Reads one connection until it ends, stalls or `signal` aborts. Resolves `true` when at least
 * one event arrived, so the caller resets its backoff only for a stream that worked.
 */
async function readStream(client: QueryClient, signal: AbortSignal): Promise<boolean> {
  const stall = new AbortController();
  const abort = (): void => {
    stall.abort();
  };
  signal.addEventListener("abort", abort, { once: true });
  let timer = setTimeout(abort, STALL_MS);
  let gotEvent = false;
  try {
    const response = await fetch(`${runtime().base}/api/v1/events`, {
      headers: { Accept: "text/event-stream", ...authHeaders() },
      cache: "no-store",
      signal: stall.signal,
    });
    const type = response.headers.get("content-type") ?? "";
    if (!response.ok || !response.body || !type.startsWith("text/event-stream")) {
      throw new Error(`events: HTTP ${response.status} ${type}`);
    }
    const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
    let buffer = "";
    for (;;) {
      // oxlint-disable-next-line no-await-in-loop -- a stream is read chunk by chunk
      const { value, done } = await reader.read();
      if (done) {
        return gotEvent;
      }
      clearTimeout(timer);
      timer = setTimeout(abort, STALL_MS);
      const parsed = parseSse(buffer + value);
      buffer = parsed.rest;
      for (const event of parsed.events) {
        if (!gotEvent) {
          gotEvent = true;
          setLive(client, true);
        }
        handle(client, event);
      }
    }
  } catch {
    // Unreachable server, auth failure, stall or abort: the caller retries.
    return gotEvent;
  } finally {
    clearTimeout(timer);
    signal.removeEventListener("abort", abort);
  }
}

function wait(ms: number, signal: AbortSignal): Promise<void> {
  if (signal.aborted) {
    return Promise.resolve();
  }
  // oxlint-disable-next-line promise/avoid-new -- a cancellable timer has no promise API in browsers
  return new Promise((resolve) => {
    const cleanup: { timer?: ReturnType<typeof setTimeout> } = {};
    const onAbort = (): void => {
      clearTimeout(cleanup.timer);
      resolve();
    };
    cleanup.timer = setTimeout(() => {
      signal.removeEventListener("abort", onAbort);
      resolve();
    }, ms);
    signal.addEventListener("abort", onAbort, { once: true });
  });
}

/** Keeps the event stream connected until `signal` aborts, retrying with backoff. */
export async function runLiveUpdates(client: QueryClient, signal: AbortSignal): Promise<void> {
  let delay = RETRY_MIN_MS;
  while (!signal.aborted) {
    // oxlint-disable-next-line no-await-in-loop -- one connection at a time
    if (await readStream(client, signal)) {
      delay = RETRY_MIN_MS;
    }
    if (signal.aborted) {
      // Stopped on purpose (tab hidden or unmounted): no polling burst on the way out.
      setLiveFlag(false);
      return;
    }
    setLive(client, false);
    // oxlint-disable-next-line no-await-in-loop -- backoff between attempts
    await wait(delay, signal);
    delay = Math.min(delay * 2, RETRY_MAX_MS);
  }
}
