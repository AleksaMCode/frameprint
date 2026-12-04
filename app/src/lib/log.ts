// Errors in the window that nothing else catches go to the app's log, so a
// problem in the interface leaves a trace as one in the Rust side does.

import { error as logError } from "@tauri-apps/plugin-log";
import { errorMessage } from "./api";

/** Sends one line to the log. */
export type Send = (message: string) => Promise<void>;

/** A thrown value as text: an Error with its stack, anything else as is. */
export function describe(reason: unknown): string {
  if (reason instanceof Error) {
    const stack = reason.stack ?? "";
    // V8 starts the stack with "Name: message"; WebKit gives only frames.
    const head = `${reason.name}: ${reason.message}`;
    return stack.startsWith(head) ? stack : `${head}\n${stack}`.trimEnd();
  }
  return errorMessage(reason);
}

/**
 * Logs every error `target` reports that nothing caught: thrown ones and
 * rejected promises. A line that cannot be sent is dropped; reporting that
 * failure would only make another one.
 */
export function logUncaughtErrors(target: Window = window, send: Send = logError): void {
  const write = (message: string): void => {
    send(message).catch(() => undefined);
  };
  target.addEventListener("error", (event) => {
    write(`uncaught error: ${describe(event.error ?? event.message)}`);
  });
  target.addEventListener("unhandledrejection", (event) => {
    write(`unhandled rejection: ${describe(event.reason)}`);
  });
}
