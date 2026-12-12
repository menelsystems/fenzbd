import { useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { runLiveUpdates } from "./live";

/** Connects the event stream while mounted (the app layout). */
export function useLiveUpdates(): void {
  const client = useQueryClient();
  useEffect(() => {
    const controller = new AbortController();
    void runLiveUpdates(client, controller.signal);
    return () => {
      controller.abort();
    };
  }, [client]);
}
