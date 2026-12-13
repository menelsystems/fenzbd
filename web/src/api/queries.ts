import { keepPreviousData, queryOptions } from "@tanstack/react-query";
import { api, isNotAvailable, sab, unwrap } from "./client";
import { pollWhenOffline } from "./live-state";
import type { ConfigTree } from "./types";

/** Polling while the event stream is down. */
const OFFLINE_POLL_MS = 5000;

export const keys = {
  all: ["fenzbd"] as const,
  version: () => [...keys.all, "version"] as const,
  overview: () => [...keys.all, "overview"] as const,
  speed: () => [...keys.all, "speed"] as const,
  settings: () => [...keys.all, "settings"] as const,
  settingsFields: () => [...keys.all, "settings-fields"] as const,
  queue: () => [...keys.all, "queue"] as const,
  history: () => [...keys.all, "history"] as const,
  articles: (nzoId: string) => [...keys.all, "articles", nzoId] as const,
  files: (nzoId: string) => [...keys.all, "files", nzoId] as const,
  config: () => [...keys.all, "config"] as const,
  configSection: (section: string) => [...keys.config(), section] as const,
  cats: () => [...keys.all, "cats"] as const,
  scripts: () => [...keys.all, "scripts"] as const,
};

export const versionQuery = queryOptions({
  queryKey: keys.version(),
  queryFn: async ({ signal }) => unwrap(await api().GET("/api/v1/version", { signal })),
  staleTime: Number.POSITIVE_INFINITY,
  retry: false,
});

export const overviewQuery = queryOptions({
  queryKey: keys.overview(),
  queryFn: async ({ signal }) => unwrap(await api().GET("/api/v1/overview", { signal })),
  refetchInterval: pollWhenOffline(OFFLINE_POLL_MS),
});

export const speedQuery = queryOptions({
  queryKey: keys.speed(),
  queryFn: async ({ signal }) => unwrap(await api().GET("/api/v1/speed", { signal })),
  refetchInterval: pollWhenOffline(OFFLINE_POLL_MS),
});

export const settingsQuery = queryOptions({
  queryKey: keys.settings(),
  queryFn: async ({ signal }) => unwrap(await api().GET("/api/v1/settings", { signal })),
});

/** Labels, notes and kinds of every setting; fixed for a given server version. */
export const settingsFieldsQuery = queryOptions({
  queryKey: keys.settingsFields(),
  queryFn: async ({ signal }) => unwrap(await api().GET("/api/v1/settings/fields", { signal })),
  staleTime: Number.POSITIVE_INFINITY,
});

export type QueueParams = { offset: number; limit: number; search: string };

export const queueQuery = (params: QueueParams) =>
  queryOptions({
    queryKey: [...keys.queue(), params] as const,
    queryFn: async ({ signal }) =>
      unwrap(
        await api().GET("/api/v1/queue", {
          params: {
            query: { offset: params.offset, limit: params.limit, ...(params.search ? { search: params.search } : {}) },
          },
          signal,
        }),
      ),
    refetchInterval: pollWhenOffline(OFFLINE_POLL_MS),
    placeholderData: keepPreviousData,
  });

export type HistoryParams = {
  offset: number;
  limit: number;
  search: string;
  status: "" | "completed" | "failed";
};

export const historyQuery = (params: HistoryParams) =>
  queryOptions({
    queryKey: [...keys.history(), params] as const,
    queryFn: async ({ signal }) =>
      unwrap(
        await api().GET("/api/v1/history", {
          params: {
            query: {
              offset: params.offset,
              limit: params.limit,
              ...(params.search ? { search: params.search } : {}),
              ...(params.status ? { status: params.status } : {}),
            },
          },
          signal,
        }),
      ),
    refetchInterval: pollWhenOffline(OFFLINE_POLL_MS),
    placeholderData: keepPreviousData,
  });

export const articlesQuery = (nzoId: string) =>
  queryOptions({
    queryKey: keys.articles(nzoId),
    queryFn: async ({ signal }) => {
      try {
        return unwrap(await api().GET("/api/v1/queue/{id}/articles", { params: { path: { id: nzoId } }, signal }));
      } catch (error) {
        if (isNotAvailable(error)) {
          return null;
        }
        throw error;
      }
    },
    refetchInterval: pollWhenOffline(OFFLINE_POLL_MS),
  });

export const filesQuery = (nzoId: string) =>
  queryOptions({
    queryKey: keys.files(nzoId),
    queryFn: async ({ signal }) =>
      unwrap(await api().GET("/api/v1/queue/{id}/files", { params: { path: { id: nzoId } }, signal })),
    refetchInterval: pollWhenOffline(OFFLINE_POLL_MS),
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
