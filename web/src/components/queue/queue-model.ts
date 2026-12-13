import type { JobPriorityValue, JobState, QueueJob } from "~/api/types";

/** Absolute queue position when dropping `dragId` before/after `targetId`. */
export function dropIndex(jobs: readonly QueueJob[], dragId: string, targetId: string, after: boolean): number | null {
  const from = jobs.findIndex((job) => job.id === dragId);
  const to = jobs.findIndex((job) => job.id === targetId);
  const target = jobs[to];
  if (from === -1 || target === undefined || from === to) {
    return null;
  }
  let position = to + (after ? 1 : 0);
  if (from < position) {
    position -= 1;
  }
  return position === from ? null : target.position - to + position;
}

/** Position after moving one step up (-1) or down (+1), or null at an edge. */
export function stepIndex(jobs: readonly QueueJob[], id: string, step: -1 | 1): number | null {
  const from = jobs.findIndex((job) => job.id === id);
  const neighbour = jobs[from + step];
  return from === -1 || neighbour === undefined ? null : neighbour.position;
}

/** Downloaded share, 0..1. */
export function jobProgress(job: QueueJob): number {
  return job.size_bytes > 0 ? Math.min(1, Math.max(0, 1 - job.remaining_bytes / job.size_bytes)) : 0;
}

export const PRIORITY_LABELS: Record<JobPriorityValue, string> = {
  default: "Default",
  force: "Force",
  high: "High",
  normal: "Normal",
  low: "Low",
  paused: "Paused",
};

export const STATE_LABELS: Record<JobState, string> = {
  queued: "Queued",
  paused: "Paused",
  downloading: "Downloading",
  grabbing: "Grabbing",
  fetching: "Fetching",
  checking: "Checking",
  propagating: "Propagating",
  quick_check: "Quick check",
  verifying: "Verifying",
  repairing: "Repairing",
  extracting: "Extracting",
  moving: "Moving",
  running: "Running script",
  completed: "Completed",
  failed: "Failed",
  deleted: "Deleted",
};

export function isPaused(job: QueueJob): boolean {
  return job.state === "paused";
}
