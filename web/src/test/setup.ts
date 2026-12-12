import "@testing-library/jest-dom/vitest";
import { cleanup } from "@testing-library/react";
import { afterAll, afterEach, beforeAll, vi } from "vitest";
import { resetMockState } from "~/mocks/handlers";
import { server } from "~/mocks/node";

// Jsdom has no 2D canvas, and no scrolling (Base UI's scroll lock calls scrollTo).
HTMLCanvasElement.prototype.getContext = () => null;
// A plain property, not a spy: `restoreMocks` would undo a spy after the first test.
Object.defineProperty(globalThis, "scrollTo", { value: vi.fn<() => void>(), writable: true });

beforeAll(() => {
  server.listen({ onUnhandledFrame: "error" });
});

afterEach(() => {
  cleanup();
  server.resetHandlers();
  resetMockState();
});

afterAll(() => {
  server.close();
});
