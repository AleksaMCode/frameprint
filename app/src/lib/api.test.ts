import { describe, expect, it } from "vitest";
import { errorMessage, isCancelled } from "./api";

describe("render errors", () => {
  it("recognises a cancelled render", () => {
    expect(isCancelled({ kind: "cancelled" })).toBe(true);
    expect(isCancelled({ kind: "failed", message: "no ffmpeg" })).toBe(false);
    expect(isCancelled("cancelled")).toBe(false);
    expect(isCancelled(null)).toBe(false);
  });

  it("turns any rejection into a message", () => {
    expect(errorMessage({ kind: "failed", message: "no ffmpeg" })).toBe("no ffmpeg");
    expect(errorMessage("there is no barcode to save yet")).toBe("there is no barcode to save yet");
    expect(errorMessage(new Error("boom"))).toBe("boom");
    expect(errorMessage(42)).toBe("42");
  });
});
