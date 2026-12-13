import { useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { runLiveUpdates } from "./live";

/**
 * Connects the event stream while mounted (the app layout) and the tab is visible. A hidden
 * tab drops its stream, so background tabs cost the server nothing and don't hold one of the
 * browser's few connections per host; queries don't poll in the background either.
 */
export function useLiveUpdates(): void {
  const client = useQueryClient();
  useEffect(() => {
    let controller: AbortController | null = null;
    const sync = (): void => {
      if (document.visibilityState === "hidden") {
        controller?.abort();
        controller = null;
      } else if (!controller) {
        controller = new AbortController();
        void runLiveUpdates(client, controller.signal);
      }
    };
    sync();
    document.addEventListener("visibilitychange", sync);
    return () => {
      document.removeEventListener("visibilitychange", sync);
      controller?.abort();
    };
  }, [client]);
}
