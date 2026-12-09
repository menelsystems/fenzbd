export type ToastTone = "info" | "error";
export type Toast = { id: number; message: string; tone: ToastTone };

const DISMISS_MS = { info: 3000, error: 7000 } as const;
const MAX_TOASTS = 4;

let toasts: readonly Toast[] = [];
let nextId = 1;
const listeners = new Set<() => void>();

function emit(): void {
  for (const listener of listeners) {
    listener();
  }
}

export function subscribeToasts(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function getToasts(): readonly Toast[] {
  return toasts;
}

export function dismissToast(id: number): void {
  toasts = toasts.filter((item) => item.id !== id);
  emit();
}

export function toast(message: string, tone: ToastTone = "info"): void {
  const id = nextId;
  nextId += 1;
  toasts = [...toasts, { id, message, tone }].slice(-MAX_TOASTS);
  emit();
  globalThis.setTimeout(() => {
    dismissToast(id);
  }, DISMISS_MS[tone]);
}

export function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
