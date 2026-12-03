/** The longest side an image may have, in pixels (as in core). */
export const MAX_SIDE = 32_768;

/** The most pixels an image may have in total (as in core). */
export const MAX_PIXELS = 100_000_000;

/** Whether `side` is a whole number of pixels from 1 to {@link MAX_SIDE}. */
export function sideValid(side: number | null): side is number {
  return side !== null && Number.isInteger(side) && side >= 1 && side <= MAX_SIDE;
}

/**
 * What is wrong with a custom `width` × `height`, for each field and the
 * total: a side outside 1 to {@link MAX_SIDE}, or both valid sides together
 * over {@link MAX_PIXELS}, which marks both.
 */
export function checkSize(
  width: number | null,
  height: number | null,
): { width: boolean; height: boolean; tooLarge: boolean } {
  const tooLarge = sideValid(width) && sideValid(height) && width * height > MAX_PIXELS;
  return {
    width: sideValid(width) && !tooLarge,
    height: sideValid(height) && !tooLarge,
    tooLarge,
  };
}

/** Where the preview canvas sits in its frame, and its pixel buffer's size. */
export interface PreviewFit {
  /** CSS width, in CSS pixels; may be fractional, or 0 for an empty frame. */
  width: number;
  /** CSS height, as `width`. */
  height: number;
  /** Width of the canvas's pixel buffer: at least 1. */
  pixelWidth: number;
  /** Height of the canvas's pixel buffer: at least 1. */
  pixelHeight: number;
}

/**
 * The largest `ratio` (width / height) shape that fits a `frameWidth` ×
 * `frameHeight` frame, and the canvas pixels for it at `scale` device pixels
 * per CSS pixel. The CSS size keeps its fractions, so even a 1 × 32768 shape
 * stays inside the frame; only the pixel buffer, which cannot be empty, is
 * raised to at least one pixel a side.
 */
export function fitPreview(
  frameWidth: number,
  frameHeight: number,
  ratio: number,
  scale: number,
): PreviewFit {
  const width = Math.max(0, Math.min(frameWidth, frameHeight * ratio));
  const height = Math.max(0, Math.min(frameHeight, width / ratio));
  return {
    width,
    height,
    pixelWidth: Math.max(1, Math.round(width * scale)),
    pixelHeight: Math.max(1, Math.round(height * scale)),
  };
}
