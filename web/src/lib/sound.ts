import { play, setEnabled, unlock } from "cuelume";
import type { Emphasis } from "cuelume";
import { useSyncExternalStore } from "react";

const KEY = "fenzbd.sound";
const listeners = new Set<() => void>();

function stored(): boolean {
  return localStorage.getItem(KEY) !== "off";
}

function store(on: boolean): void {
  localStorage.setItem(KEY, on ? "on" : "off");
  setEnabled(on);
  for (const listener of listeners) {
    listener();
  }
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** Whether interface sounds are on. Kept in localStorage; on by default. */
export function useSoundEnabled(): boolean {
  return useSyncExternalStore(subscribe, stored, () => true);
}

/** Applies the saved setting to cuelume, which keeps none of its own. */
export function restoreSound(): void {
  setEnabled(stored());
}

/**
 * Plays `close` when a popup is dismissed by Escape or a press outside it. Its own controls carry
 * `data-cuelume-*` attributes, so their clicks already sound.
 */
export function playDismiss(open: boolean, reason: string, emphasis: Emphasis = "normal"): void {
  if (!open && (reason === "escape-key" || reason === "outside-press")) {
    play("close", { emphasis });
  }
}

/** Call from the click that changes it: turning sound on needs that gesture to start audio. */
export async function setSoundEnabled(on: boolean): Promise<void> {
  store(on);
  if (on && !(await unlock())) {
    // The browser refused audio, so sound is not actually on.
    store(false);
  }
}
