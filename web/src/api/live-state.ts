/** Whether the event stream (`live.ts`) is connected; read by queries to decide whether to poll. */

let live = false;

export function isLive(): boolean {
  return live;
}

export function setLiveFlag(next: boolean): void {
  live = next;
}

/** A `refetchInterval` that polls only while the event stream is down. */
export function pollWhenOffline(intervalMs: number): () => number | false {
  return () => (live ? false : intervalMs);
}
