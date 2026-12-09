import { useMutation, useQueryClient } from "@tanstack/react-query";
import type { QueryKey } from "@tanstack/react-query";
import { sab } from "./client";
import type { Params } from "./client";
import { keys } from "./queries";
import { setApiKey } from "./runtime";
import type { ConfigItem, Overview, Queue, QueueSlot, TestResult } from "./types";
import { toast } from "~/lib/toast-store";

type Snapshot = [QueryKey, unknown][];

/** Applies `update` to every cached page of the queue and returns what to roll back to. */
function useOptimisticQueue() {
  const client = useQueryClient();
  return {
    async apply(update: (queue: Queue) => Queue): Promise<Snapshot> {
      await client.cancelQueries({ queryKey: keys.queue() });
      const snapshot = client.getQueriesData({ queryKey: keys.queue() });
      client.setQueriesData<Queue>({ queryKey: keys.queue() }, (old) => (old ? update(old) : old));
      return snapshot;
    },
    rollback(snapshot: Snapshot | undefined) {
      for (const [key, data] of snapshot ?? []) {
        client.setQueryData(key, data);
      }
    },
  };
}

function mapSlots(queue: Queue, ids: readonly string[], change: (slot: QueueSlot) => QueueSlot): Queue {
  const targets = new Set(ids);
  return { ...queue, slots: queue.slots.map((slot) => (targets.has(slot.nzo_id) ? change(slot) : slot)) };
}

const PRIORITY_NAMES: Record<number, string> = { 2: "Force", 1: "High", 0: "Normal", [-1]: "Low" };

export type JobAction =
  | { kind: "pause"; ids: string[] }
  | { kind: "resume"; ids: string[] }
  | { kind: "delete"; ids: string[]; deleteFiles: boolean }
  | { kind: "priority"; ids: string[]; priority: number }
  | { kind: "category"; ids: string[]; category: string }
  | { kind: "pp"; ids: string[]; pp: number }
  | { kind: "script"; ids: string[]; script: string }
  | { kind: "rename"; ids: [string]; name: string }
  | { kind: "move"; ids: [string]; to: number };

function sendJobAction(action: JobAction): Promise<unknown> {
  const value = action.ids.join(",");
  switch (action.kind) {
    case "pause":
    case "resume": {
      return sab("queue", { name: action.kind, value });
    }
    case "delete": {
      return sab("queue", { name: "delete", value, del_files: action.deleteFiles });
    }
    case "priority": {
      return sab("queue", { name: "priority", value, value2: action.priority });
    }
    case "category": {
      return sab("change_cat", { value, value2: action.category });
    }
    case "pp": {
      return sab("change_opts", { value, value2: action.pp });
    }
    case "script": {
      return sab("change_script", { value, value2: action.script });
    }
    case "rename": {
      return sab("queue", { name: "rename", value, value2: action.name });
    }
    case "move": {
      return sab("switch", { value, value2: action.to });
    }
    default: {
      return Promise.resolve(action satisfies never);
    }
  }
}

function moveSlot(queue: Queue, id: string, to: number): Queue {
  const from = queue.slots.findIndex((slot) => slot.nzo_id === id);
  const moving = queue.slots[from];
  if (from === -1 || moving === undefined) {
    return queue;
  }
  const rest = queue.slots.toSpliced(from, 1);
  const target = Math.max(0, Math.min(rest.length, to - queue.start));
  return { ...queue, slots: rest.toSpliced(target, 0, moving) };
}

/** Pure optimistic transform for a job action. */
export function applyJobAction(queue: Queue, action: JobAction): Queue {
  switch (action.kind) {
    case "pause": {
      return mapSlots(queue, action.ids, (slot) => ({ ...slot, status: "Paused" }));
    }
    case "resume": {
      return mapSlots(queue, action.ids, (slot) => ({ ...slot, status: "Queued" }));
    }
    case "delete": {
      const removed = new Set(action.ids);
      return {
        ...queue,
        slots: queue.slots.filter((slot) => !removed.has(slot.nzo_id)),
        noofslots: Math.max(0, queue.noofslots - action.ids.length),
      };
    }
    case "priority": {
      const name = PRIORITY_NAMES[action.priority];
      return name === undefined ? queue : mapSlots(queue, action.ids, (slot) => ({ ...slot, priority: name }));
    }
    case "category": {
      return mapSlots(queue, action.ids, (slot) => ({ ...slot, cat: action.category }));
    }
    case "pp": {
      return mapSlots(queue, action.ids, (slot) => ({ ...slot, unpackopts: String(action.pp) }));
    }
    case "script": {
      return mapSlots(queue, action.ids, (slot) => ({ ...slot, script: action.script }));
    }
    case "rename": {
      return mapSlots(queue, action.ids, (slot) => ({ ...slot, filename: action.name }));
    }
    case "move": {
      return moveSlot(queue, action.ids[0], action.to);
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

export function useGlobalPause() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (action: GlobalPause) =>
      action.kind === "pause_for" ? sab("config", { name: "set_pause", value: action.minutes }) : sab(action.kind),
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
    mutationFn: (value: string) => sab("config", { name: "speedlimit", value }),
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
  cat?: string;
  priority?: number;
  pp?: number;
  nzbname?: string;
  password?: string;
};

function addParams(add: AddNzb): Params {
  return {
    cat: add.cat,
    priority: add.priority,
    pp: add.pp,
    nzbname: add.nzbname || undefined,
    password: add.password || undefined,
  };
}

export function useAddNzb() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (add: AddNzb) => {
      if (add.files && add.files.length > 0) {
        return sab<{ status: boolean; nzo_ids: string[] }>("addfile", addParams(add), { files: add.files });
      }
      return sab<{ status: boolean; nzo_ids: string[] }>("addurl", { name: add.url, ...addParams(add) });
    },
    onSuccess: (result) => {
      const count = result.nzo_ids.length;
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
  | { kind: "retry"; id: string }
  | { kind: "retry_all" }
  | { kind: "delete"; ids: string[]; deleteFiles: boolean; archive: boolean };

export function useHistoryAction() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (action: HistoryAction) => {
      if (action.kind === "retry") {
        return sab("retry", { value: action.id });
      }
      if (action.kind === "retry_all") {
        return sab("retry_all");
      }
      return sab("history", {
        name: "delete",
        value: action.ids.join(","),
        del_files: action.deleteFiles,
        archive: action.archive,
      });
    },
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
    onSettled: () => client.invalidateQueries({ queryKey: keys.config() }),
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
    onSettled: () => client.invalidateQueries({ queryKey: keys.config() }),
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
    onSettled: () => client.invalidateQueries({ queryKey: keys.config() }),
    onSuccess: (apikey) => {
      setApiKey(apikey);
      toast("API key replaced");
    },
  });
}
