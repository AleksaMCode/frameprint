import { describe as group, expect, it } from "vitest";
import { describe, logUncaughtErrors } from "./log";

/** An event of `type` carrying `fields`, as the window would send it. */
function event(type: string, fields: Record<string, unknown>): Event {
  return Object.assign(new Event(type), fields);
}

/** A stand-in window, and every line sent to the log from it. */
function watched(send?: (message: string) => Promise<void>): {
  target: EventTarget;
  lines: string[];
} {
  const target = new EventTarget();
  const lines: string[] = [];
  logUncaughtErrors(
    target as unknown as Window,
    send ??
      ((message) => {
        lines.push(message);
        return Promise.resolve();
      }),
  );
  return { target, lines };
}

group("logging the window's errors", () => {
  it("describes errors with their stack, and other values as text", () => {
    const error = new TypeError("x is undefined");
    error.stack = "TypeError: x is undefined\n    at draw (draw.ts:3:7)";
    expect(describe(error)).toBe("TypeError: x is undefined\n    at draw (draw.ts:3:7)");
    // WebKit's stack has only the frames, so the message comes first.
    error.stack = "draw@draw.ts:3:7";
    expect(describe(error)).toBe("TypeError: x is undefined\ndraw@draw.ts:3:7");
    delete error.stack;
    expect(describe(error)).toBe("TypeError: x is undefined");
    expect(describe({ kind: "failed", message: "no ffmpeg" })).toBe("no ffmpeg");
    expect(describe("plain")).toBe("plain");
  });

  it("logs uncaught errors and unhandled rejections", () => {
    const { target, lines } = watched();
    target.dispatchEvent(event("error", { error: new RangeError("too many stripes") }));
    target.dispatchEvent(event("error", { error: null, message: "Script error." }));
    target.dispatchEvent(event("unhandledrejection", { reason: "the save failed" }));
    expect(lines).toHaveLength(3);
    expect(lines[0]).toMatch(/^uncaught error: RangeError: too many stripes/);
    expect(lines[1]).toBe("uncaught error: Script error.");
    expect(lines[2]).toBe("unhandled rejection: the save failed");
  });

  it("drops a line that cannot be sent, without a new error", async () => {
    let tries = 0;
    const { target } = watched(() => {
      tries += 1;
      return Promise.reject(new Error("the log is gone"));
    });
    target.dispatchEvent(event("unhandledrejection", { reason: "first" }));
    // Let the failed send settle: an unhandled rejection would fail the test.
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(tries).toBe(1);
  });
});
