import { useMutation, useQueryClient } from "@tanstack/react-query";
import type { QueryKey } from "@tanstack/react-query";
import { api, sab, unwrap, unwrapEmpty } from "./client";
import type { Params } from "./client";
import { keys } from "./queries";
import { setApiKey } from "./runtime";
import type {
  AddOptions,
  ConfigItem,
  JobPriorityValue,
  Overview,
  PostProcessingValue,
  QueueJob,
  QueuePage,
  SpeedLimitValue,
  TestResult,
} from "./types";
import { toast } from "~/lib/toast-store";

type Snapshot = [QueryKey, unknown][];

const SECONDS_PER_MINUTE = 60;

/** Applies `update` to every cached page of the queue and returns what to roll back to. */
function useOptimisticQueue() {
  const client = useQueryClient();
  return {
    async apply(update: (queue: QueuePage) => QueuePage): Promise<Snapshot> {
      await client.cancelQueries({ queryKey: keys.queue() });
      const snapshot = client.getQueriesData({ queryKey: keys.queue() });
      client.setQueriesData<QueuePage>({ queryKey: keys.queue() }, (old) => (old ? update(old) : old));
      return snapshot;
    },
    rollback(snapshot: Snapshot | undefined) {
      for (const [key, data] of snapshot ?? []) {
        client.setQueryData(key, data);
      }
    },
  };
}

function mapJobs(queue: QueuePage, ids: readonly string[], change: (job: QueueJob) => QueueJob): QueuePage {
  const targets = new Set(ids);
  return { ...queue, items: queue.items.map((job) => (targets.has(job.id) ? change(job) : job)) };
}

export type JobAction =
  | { kind: "pause"; ids: string[] }
  | { kind: "resume"; ids: string[] }
  | { kind: "delete"; ids: string[]; deleteFiles: boolean }
  | { kind: "priority"; ids: string[]; priority: JobPriorityValue }
  | { kind: "category"; ids: string[]; category: string }
  | { kind: "pp"; ids: string[]; pp: PostProcessingValue }
  | { kind: "rename"; ids: [string]; name: string }
  | { kind: "move"; ids: [string]; to: number };

function bulk(ids: string[], action: Record<string, unknown> & { action: string }): Promise<unknown> {
  return api()
    .POST("/api/v1/queue/bulk", { body: { ids, ...action } as never })
    .then(unwrapEmpty);
}

async function sendJobAction(action: JobAction): Promise<unknown> {
  switch (action.kind) {
    case "pause":
    case "resume": {
      return bulk(action.ids, { action: action.kind });
    }
    case "delete": {
      return bulk(action.ids, { action: "delete", delete_files: action.deleteFiles });
    }
    case "priority": {
      return bulk(action.ids, { action: "priority", priority: action.priority });
    }
    case "category": {
      return bulk(action.ids, { action: "category", category: action.category });
    }
    case "pp": {
      return bulk(action.ids, { action: "post_processing", post_processing: action.pp });
    }
    case "rename": {
      return unwrapEmpty(
        await api().PATCH("/api/v1/queue/{id}", {
          params: { path: { id: action.ids[0] } },
          body: { name: action.name },
        }),
      );
    }
    case "move": {
      return unwrapEmpty(
        await api().POST("/api/v1/queue/{id}/move", {
          params: { path: { id: action.ids[0] } },
          body: { position: action.to },
        }),
      );
    }
    default: {
      return action satisfies never;
    }
  }
}

function moveJob(queue: QueuePage, id: string, to: number): QueuePage {
  const from = queue.items.findIndex((job) => job.id === id);
  const moving = queue.items[from];
  const [first] = queue.items;
  if (from === -1 || moving === undefined || first === undefined) {
    return queue;
  }
  const rest = queue.items.toSpliced(from, 1);
  const target = Math.max(0, Math.min(rest.length, to - first.position));
  return { ...queue, items: rest.toSpliced(target, 0, moving) };
}

/** Pure optimistic transform for a job action. */
export function applyJobAction(queue: QueuePage, action: JobAction): QueuePage {
  switch (action.kind) {
    case "pause": {
      return mapJobs(queue, action.ids, (job) => ({ ...job, state: "paused" }));
    }
    case "resume": {
      return mapJobs(queue, action.ids, (job) => ({ ...job, state: "queued" }));
    }
    case "delete": {
      const removed = new Set(action.ids);
      return {
        ...queue,
        items: queue.items.filter((job) => !removed.has(job.id)),
        total: Math.max(0, queue.total - action.ids.length),
      };
    }
    case "priority": {
      return mapJobs(queue, action.ids, (job) => ({ ...job, priority: action.priority }));
    }
    case "category": {
      return mapJobs(queue, action.ids, (job) => ({ ...job, category: action.category }));
    }
    case "pp": {
      return mapJobs(queue, action.ids, (job) => ({ ...job, post_processing: action.pp }));
    }
    case "rename": {
      return mapJobs(queue, action.ids, (job) => ({ ...job, name: action.name }));
    }
    case "move": {
      return moveJob(queue, action.ids[0], action.to);
    }
    default: {
      return action satisfies never;
    }
  }
}

export function useJobAction() {
  const client = useQueryClient();
  const optimistic = useOptimisticQueue();
  return useMutation({
    mutationFn: sendJobAction,
    onMutate: (action) => optimistic.apply((queue) => applyJobAction(queue, action)),
    onError: (_error, _action, snapshot) => {
      optimistic.rollback(snapshot);
    },
    onSettled: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: keys.queue() }),
        client.invalidateQueries({ queryKey: keys.overview() }),
      ]),
  });
}

export type GlobalPause = { kind: "pause" } | { kind: "resume" } | { kind: "pause_for"; minutes: number };

async function sendPause(action: GlobalPause): Promise<unknown> {
  if (action.kind === "resume") {
    return unwrapEmpty(await api().POST("/api/v1/status/resume"));
  }
  const body = action.kind === "pause_for" ? { duration_secs: action.minutes * SECONDS_PER_MINUTE } : {};
  return unwrapEmpty(await api().POST("/api/v1/status/pause", { body }));
}

export function useGlobalPause() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: sendPause,
    onMutate: async (action) => {
      await client.cancelQueries({ queryKey: keys.overview() });
      const previous = client.getQueryData<Overview>(keys.overview());
      client.setQueryData<Overview>(keys.overview(), (old) => old && { ...old, paused: action.kind !== "resume" });
      return previous;
    },
    onError: (_error, _action, previous) => {
      if (previous) {
        client.setQueryData(keys.overview(), previous);
      }
    },
    onSettled: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: keys.overview() }),
        client.invalidateQueries({ queryKey: keys.queue() }),
      ]),
  });
}

export function useSpeedLimit() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: async (limit: SpeedLimitValue | null) =>
      unwrapEmpty(await api().PUT("/api/v1/status/speed-limit", { body: { limit } })),
    onSettled: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: keys.overview() }),
        client.invalidateQueries({ queryKey: keys.queue() }),
      ]),
  });
}

export type AddNzb = {
  files?: File[];
  url?: string;
  category?: string;
  priority?: JobPriorityValue;
  postProcessing?: PostProcessingValue;
  name?: string;
  password?: string;
};

function addOptions(add: AddNzb): AddOptions {
  return {
    ...(add.category ? { category: add.category } : {}),
    ...(add.priority ? { priority: add.priority } : {}),
    ...(add.postProcessing ? { post_processing: add.postProcessing } : {}),
    ...(add.name ? { name: add.name } : {}),
    ...(add.password ? { password: add.password } : {}),
  };
}

async function sendAdd(add: AddNzb): Promise<{ ids: string[] }> {
  if (add.files && add.files.length > 0) {
    const form = new FormData();
    for (const file of add.files) {
      form.append("file", file, file.name);
    }
    form.append("options", JSON.stringify(addOptions(add)));
    // The schema types the multipart body field by field; FormData is sent as-is.
    return unwrap(
      await api().POST("/api/v1/queue", {
        body: form as unknown as never,
        bodySerializer: (body) => body as unknown as FormData,
      }),
    );
  }
  return unwrap(await api().POST("/api/v1/queue/url", { body: { url: add.url ?? "", ...addOptions(add) } }));
}

export function useAddNzb() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: sendAdd,
    onSuccess: (result) => {
      const count = result.ids.length;
      toast(`Added ${count} job${count === 1 ? "" : "s"}`);
    },
    onSettled: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: keys.queue() }),
        client.invalidateQueries({ queryKey: keys.overview() }),
      ]),
  });
}

export type HistoryAction =
  { kind: "retry"; id: string } | { kind: "retry_all" } | { kind: "delete"; ids: string[]; deleteFiles: boolean };

async function sendHistoryAction(action: HistoryAction): Promise<unknown> {
  if (action.kind === "retry") {
    return unwrap(await api().POST("/api/v1/history/{id}/retry", { params: { path: { id: action.id } } }));
  }
  if (action.kind === "retry_all") {
    return unwrap(await api().POST("/api/v1/history/retry-failed"));
  }
  return Promise.all(
    action.ids.map(async (id) =>
      unwrapEmpty(
        await api().DELETE("/api/v1/history/{id}", {
          params: { path: { id }, query: { delete_files: action.deleteFiles } },
        }),
      ),
    ),
  );
}

export function useHistoryAction() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: sendHistoryAction,
    onSettled: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: keys.history() }),
        client.invalidateQueries({ queryKey: keys.overview() }),
      ]),
  });
}

/** `set_config` for one keyword of a flat section such as `misc`. */
export function useSetConfig() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (change: { section: string; keyword: string; value: string }) => sab("set_config", change),
    onSettled: async () => {
      await client.invalidateQueries({ queryKey: keys.config() });
      await client.invalidateQueries({ queryKey: keys.settings() });
    },
  });
}

type ConfigChange = { section: string; keyword: string; value: string };

async function applyInOrder(changes: readonly ConfigChange[]): Promise<void> {
  const [first, ...rest] = changes;
  if (first) {
    await sab("set_config", first);
    await applyInOrder(rest);
  }
}

/** Applies several `set_config` changes one after another (each call rewrites the ini). */
export function useSetConfigMany() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (changes: ConfigChange[]) => applyInOrder(changes),
    onSettled: async () => {
      await client.invalidateQueries({ queryKey: keys.config() });
      await client.invalidateQueries({ queryKey: keys.settings() });
    },
  });
}

/** Creates or updates an item of a list section (servers, categories, rss, sorters). */
export function useSaveConfigItem() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ section, item }: { section: string; item: ConfigItem }) => {
      const params: Params = { section };
      for (const [key, value] of Object.entries(item)) {
        params[key] = Array.isArray(value) ? value.join(",") : value;
      }
      return sab("set_config", params);
    },
    onSettled: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: keys.config() }),
        client.invalidateQueries({ queryKey: keys.overview() }),
      ]),
  });
}

export function useDeleteConfigItem() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ section, name }: { section: string; name: string }) => sab("del_config", { section, keyword: name }),
    onSettled: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: keys.config() }),
        client.invalidateQueries({ queryKey: keys.overview() }),
      ]),
  });
}

export function useTestServer() {
  return useMutation({
    mutationFn: async (server: ConfigItem) => {
      const params: Params = { name: "test_server", server: String(server["name"] ?? "") };
      for (const field of ["host", "port", "username", "password", "connections", "timeout", "ssl", "ssl_verify"]) {
        const value = server[field];
        if (typeof value === "string" || typeof value === "number" || typeof value === "boolean") {
          params[field] = value;
        }
      }
      const res = await sab<{ value: TestResult }>("config", params);
      return res.value;
    },
  });
}

export function useUnblockServer() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (id: string) => sab("status", { name: "unblock_server", value: id }),
    onSettled: () => client.invalidateQueries({ queryKey: keys.overview() }),
  });
}

export function useRegenerateApiKey() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: async () => {
      const res = await sab<{ apikey: string }>("config", { name: "set_apikey" });
      return res.apikey;
    },
    onSettled: async () => {
      await client.invalidateQueries({ queryKey: keys.config() });
      await client.invalidateQueries({ queryKey: keys.settings() });
    },
    onSuccess: (apikey) => {
      setApiKey(apikey);
      toast("API key replaced");
    },
  });
}

/**
 * Changes settings with a JSON merge patch: only what is in `patch` changes; `null` removes an
 * item or resets a field. The response is the new settings.
 */
export function useUpdateSettings() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: async (patch: Record<string, unknown>) =>
      unwrap(await api().PATCH("/api/v1/settings", { body: patch as never })),
    onSuccess: (view) => {
      client.setQueryData(keys.settings(), view);
      // Servers and categories feed other screens.
      void client.invalidateQueries({ queryKey: keys.overview() });
      void client.invalidateQueries({ queryKey: keys.cats() });
    },
  });
}
