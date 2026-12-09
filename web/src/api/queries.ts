import { keepPreviousData, queryOptions } from "@tanstack/react-query";
import { fenzbd, isNotAvailable, sab } from "./client";
import { overviewFromSab } from "./sab-overview";
import type { ArticleMap, ConfigTree, FullStatus, History, JobFile, Overview, Queue, VersionInfo } from "./types";

export const FAST_POLL_MS = 1000;
export const HISTORY_POLL_MS = 5000;
const FILES_POLL_MS = 2000;
const STATUS_POLL_MS = 2000;

export const keys = {
  all: ["fenzbd"] as const,
  version: () => [...keys.all, "version"] as const,
  overview: () => [...keys.all, "overview"] as const,
  queue: () => [...keys.all, "queue"] as const,
  history: () => [...keys.all, "history"] as const,
  articles: (nzoId: string) => [...keys.all, "articles", nzoId] as const,
  files: (nzoId: string) => [...keys.all, "files", nzoId] as const,
  config: () => [...keys.all, "config"] as const,
  configSection: (section: string) => [...keys.config(), section] as const,
  cats: () => [...keys.all, "cats"] as const,
  scripts: () => [...keys.all, "scripts"] as const,
  status: () => [...keys.all, "status"] as const,
};

/** `null` when the server has no `/fenzbd/v1` (plain SABnzbd). */
export const versionQuery = queryOptions({
  queryKey: keys.version(),
  queryFn: async ({ signal }) => {
    try {
      return await fenzbd<VersionInfo>("version", signal);
    } catch (error) {
      if (isNotAvailable(error)) {
        return null;
      }
      throw error;
    }
  },
  staleTime: Number.POSITIVE_INFINITY,
  retry: false,
});

/** When `/fenzbd/v1/overview` last answered "not available" (ms), so it is re-probed now and then. */
let dashboardMissingSince: number | null = null;
const REDETECT_MS = 60_000;

function dashboardWorthTrying(now: number): boolean {
  return dashboardMissingSince === null || now - dashboardMissingSince > REDETECT_MS;
}

export const overviewQuery = queryOptions({
  queryKey: keys.overview(),
  queryFn: async ({ signal }): Promise<Overview> => {
    const now = Date.now();
    if (dashboardWorthTrying(now)) {
      try {
        const overview = await fenzbd<Overview>("overview", signal);
        dashboardMissingSince = null;
        return overview;
      } catch (error) {
        if (!isNotAvailable(error)) {
          throw error;
        }
        dashboardMissingSince = now;
      }
    }
    return overviewFromSab(signal);
  },
  refetchInterval: FAST_POLL_MS,
});

export type QueueParams = { start: number; limit: number; search: string };

export const queueQuery = (params: QueueParams) =>
  queryOptions({
    queryKey: [...keys.queue(), params] as const,
    queryFn: async ({ signal }) => {
      const res = await sab<{ queue: Queue }>(
        "queue",
        { start: params.start, limit: params.limit, search: params.search || undefined },
        { signal },
      );
      return res.queue;
    },
    refetchInterval: FAST_POLL_MS,
    placeholderData: keepPreviousData,
  });

export type HistoryParams = { start: number; limit: number; search: string; status: string };

export const historyQuery = (params: HistoryParams) =>
  queryOptions({
    queryKey: [...keys.history(), params] as const,
    queryFn: async ({ signal }) => {
      const res = await sab<{ history: History }>(
        "history",
        {
          start: params.start,
          limit: params.limit,
          search: params.search || undefined,
          status: params.status || undefined,
        },
        { signal },
      );
      return res.history;
    },
    refetchInterval: HISTORY_POLL_MS,
    placeholderData: keepPreviousData,
  });

export const articlesQuery = (nzoId: string) =>
  queryOptions({
    queryKey: keys.articles(nzoId),
    queryFn: async ({ signal }) => {
      try {
        return await fenzbd<ArticleMap>(`jobs/${encodeURIComponent(nzoId)}/articles`, signal);
      } catch (error) {
        if (isNotAvailable(error)) {
          return null;
        }
        throw error;
      }
    },
    refetchInterval: FAST_POLL_MS,
  });

export const filesQuery = (nzoId: string) =>
  queryOptions({
    queryKey: keys.files(nzoId),
    queryFn: async ({ signal }) => {
      const res = await sab<{ files: JobFile[] }>("get_files", { value: nzoId }, { signal });
      return res.files;
    },
    refetchInterval: FILES_POLL_MS,
  });

export const configQuery = (section: string) =>
  queryOptions({
    queryKey: keys.configSection(section),
    queryFn: async ({ signal }) => {
      const res = await sab<{ config: ConfigTree }>("get_config", { section }, { signal });
      return res.config[section] ?? null;
    },
  });

export const catsQuery = queryOptions({
  queryKey: keys.cats(),
  queryFn: async ({ signal }) => {
    const res = await sab<{ categories: string[] }>("get_cats", {}, { signal });
    return res.categories;
  },
  staleTime: 60_000,
});

export const scriptsQuery = queryOptions({
  queryKey: keys.scripts(),
  queryFn: async ({ signal }) => {
    const res = await sab<{ scripts: string[] }>("get_scripts", {}, { signal });
    return res.scripts;
  },
  staleTime: 60_000,
});

export const statusQuery = queryOptions({
  queryKey: keys.status(),
  queryFn: async ({ signal }) => {
    const res = await sab<{ status: FullStatus }>("fullstatus", { skip_dashboard: 1 }, { signal });
    return res.status;
  },
  refetchInterval: STATUS_POLL_MS,
});
