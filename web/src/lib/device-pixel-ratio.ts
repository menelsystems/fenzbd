import { useSyncExternalStore } from "react";

function current(): number {
  return typeof globalThis.devicePixelRatio === "number" && globalThis.devicePixelRatio > 0
    ? globalThis.devicePixelRatio
    : 1;
}

/**
 * Notifies on zoom or a move to a screen with another pixel density: a `resolution` media
 * query only matches the ratio it was made for, so it is re-armed after every change.
 */
function subscribe(onChange: () => void): () => void {
  if (typeof globalThis.matchMedia !== "function") {
    return () => {
      // Nothing to unsubscribe from.
    };
  }
  let query = globalThis.matchMedia(`(resolution: ${current()}dppx)`);
  const listener = () => {
    query.removeEventListener("change", listener);
    query = globalThis.matchMedia(`(resolution: ${current()}dppx)`);
    query.addEventListener("change", listener);
    onChange();
  };
  query.addEventListener("change", listener);
  return () => {
    query.removeEventListener("change", listener);
  };
}

const serverRatio = () => 1;

export function useDevicePixelRatio(): number {
  return useSyncExternalStore(subscribe, current, serverRatio);
}
