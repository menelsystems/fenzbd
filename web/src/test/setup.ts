import "@testing-library/jest-dom/vitest";
import { cleanup } from "@testing-library/react";
import { afterAll, afterEach, beforeAll } from "vitest";
import { resetMockState } from "~/mocks/handlers";
import { server } from "~/mocks/node";

// Jsdom has neither <dialog> modality nor a 2D canvas. Like a browser, `close()` queues the
// `close` event as a task rather than dispatching it synchronously.
HTMLDialogElement.prototype.showModal = function showModal(this: HTMLDialogElement) {
  this.setAttribute("open", "");
};
HTMLDialogElement.prototype.close = function close(this: HTMLDialogElement) {
  if (!this.hasAttribute("open")) {
    return;
  }
  this.removeAttribute("open");
  setTimeout(() => {
    this.dispatchEvent(new Event("close"));
  }, 0);
};
HTMLCanvasElement.prototype.getContext = () => null;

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
