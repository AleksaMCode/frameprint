import { describe, expect, it } from "vitest";
import { checkSize, fitPreview, MAX_PIXELS, MAX_SIDE, sideValid } from "./size";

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

describe("fitPreview", () => {
  it("fits ordinary shapes to the frame's width or height", () => {
    // Wider than the frame: full width.
    expect(fitPreview(800, 600, 1200 / 300, 1)).toEqual({
      width: 800,
      height: 200,
      pixelWidth: 800,
      pixelHeight: 200,
    });
    // Taller: full height.
    expect(fitPreview(800, 600, 1, 2)).toEqual({
      width: 600,
      height: 600,
      pixelWidth: 1200,
      pixelHeight: 1200,
    });
  });

  it("keeps an extreme shape inside the frame", () => {
    // 1 × 32768 in 800 × 600: under a pixel wide, never taller than the frame.
    const tall = fitPreview(800, 600, 1 / MAX_SIDE, 1);
    expect(tall.height).toBe(600);
    expect(tall.width).toBeCloseTo(600 / MAX_SIDE, 10);
    expect(tall.pixelWidth).toBe(1);
    expect(tall.pixelHeight).toBe(600);
    // 32768 × 1: under a pixel tall, never wider than the frame.
    const wide = fitPreview(800, 600, MAX_SIDE, 1.5);
    expect(wide.width).toBe(800);
    expect(wide.height).toBeCloseTo(800 / MAX_SIDE, 10);
    expect(wide.pixelWidth).toBe(1200);
    expect(wide.pixelHeight).toBe(1);
  });

  it("gives an empty frame an empty preview but a one-pixel buffer", () => {
    expect(fitPreview(0, 0, 16 / 9, 1)).toEqual({
      width: 0,
      height: 0,
      pixelWidth: 1,
      pixelHeight: 1,
    });
  });
});
