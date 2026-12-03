import { describe, expect, it } from "vitest";
import { checkSize, MAX_PIXELS, MAX_SIDE, sideValid } from "./size";

describe("sideValid", () => {
  it("takes whole pixels from 1 to the longest side", () => {
    expect(sideValid(1)).toBe(true);
    expect(sideValid(MAX_SIDE)).toBe(true);
    for (const side of [null, 0, -5, 1.5, MAX_SIDE + 1, Number.NaN]) {
      expect(sideValid(side)).toBe(false);
    }
  });
});

describe("checkSize", () => {
  it("passes sizes within the limits, up to the exact pixel total", () => {
    const fine = { width: true, height: true, tooLarge: false };
    expect(checkSize(1920, 1080)).toEqual(fine);
    expect(checkSize(10_000, 10_000)).toEqual(fine);
    expect(checkSize(MAX_SIDE, 3051)).toEqual(fine);
    expect(MAX_SIDE * 3051).toBeLessThanOrEqual(MAX_PIXELS);
  });

  it("marks only the bad side", () => {
    expect(checkSize(0, 1080)).toEqual({ width: false, height: true, tooLarge: false });
    expect(checkSize(1920, null)).toEqual({ width: true, height: false, tooLarge: false });
    expect(checkSize(MAX_SIDE + 1, 1)).toEqual({ width: false, height: true, tooLarge: false });
  });

  it("marks both sides when together they are too many pixels", () => {
    expect(checkSize(20_000, 6_000)).toEqual({ width: false, height: false, tooLarge: true });
    expect(checkSize(10_001, 10_000).tooLarge).toBe(true);
    // A bad side is its own problem, not too many pixels.
    expect(checkSize(40_000, 6_000).tooLarge).toBe(false);
  });
});
