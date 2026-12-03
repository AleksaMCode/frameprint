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
