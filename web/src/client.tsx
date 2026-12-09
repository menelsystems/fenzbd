import { StartClient } from "@tanstack/react-start/client";
import { StrictMode, startTransition } from "react";
import { hydrateRoot } from "react-dom/client";

/** `pnpm dev` without VITE_FENZBD_URL serves canned data from MSW. Never part of a build. */
async function startMocks(): Promise<void> {
  if (import.meta.env.DEV && !import.meta.env["VITE_FENZBD_URL"]) {
    const { worker } = await import("./mocks/browser");
    await worker.start({ onUnhandledRequest: "bypass", quiet: true });
  }
}

void startMocks().then(() => {
  startTransition(() => {
    hydrateRoot(
      document,
      <StrictMode>
        <StartClient />
      </StrictMode>,
    );
  });
});
