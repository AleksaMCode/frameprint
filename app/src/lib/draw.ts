// Drawing a barcode preview on a canvas, matching the saved PNG and SVG:
// strip column x shows stripe floor(x × n / width); wheel slice i covers
// i / n to (i + 1) / n of a turn, clockwise from 12 o'clock; ring i covers
// i / n to (i + 1) / n of the radius, from the centre outward (or, for
// rings-in, from the rim inward), and squares the same as frames in the
// canvas's shape; a spiral's stripes each cover the same
// length of its band, which coils clockwise outward from 12 o'clock; a
// grid's rows each hold the same length of time, read like text; a skyline
// is the strip with each stripe a bar as tall as it is light, scaled to the
// film, standing on the bottom or (waveform) mirrored about the middle; a
// sunburst bends it around a circle, one ray per stripe, like wheel slices.

/** A run of equal neighbouring stripes. */
export interface Run {
  first: number;
  length: number;
  colour: string;
}

/** A slice to paint, from `start` to `end` in fractions of a turn. */
export interface Piece {
  start: number;
  end: number;
  colour: string;
}

export type Layout =
  | "strip"
  | "strip-vertical"
  | "wheel"
  | "rings"
  | "rings-in"
  | "squares"
  | "squares-in"
  | "spiral"
  | "grid"
  | "skyline"
  | "waveform"
  | "sunburst";

/** The settings that only some layouts use. */
export interface Shape {
  /** The wheel's hole, as a percentage of its diameter. */
  hole: number;
  /** Rings that each cover the same area, rather than being as wide. */
  equalArea: boolean;
  /** How many times the spiral goes round. */
  turns: number;
  /** How long a grid's row is, in seconds. */
  rowSeconds: number;
  /** The film's length in milliseconds (0 if unknown), for a grid's rows. */
  durationMs: number;
}

/** The gap between a grid's rows, as a fraction of the distance between them. */
export const GRID_GAP = 0.1;

/** The gap between a spiral's coils, as a fraction of the distance between them. */
export const SPIRAL_GAP = 0.1;

/** Points per turn along a spiral's edges, plenty for a preview. */
const SPIRAL_STEPS_PER_TURN = 360;

/** Equal neighbouring colours merged into runs. */
export function runs(colours: readonly string[]): Run[] {
  const result: Run[] = [];
  colours.forEach((colour, index) => {
    const last = result.at(-1);
    if (last?.colour === colour) {
      last.length += 1;
    } else {
      result.push({ first: index, length: 1, colour });
    }
  });
  return result;
}

/** The stripe strip column `x` of `width` shows, of `count` stripes. */
export function stripeForColumn(x: number, width: number, count: number): number {
  return Math.min(count - 1, Math.floor((x * count) / width));
}

/**
 * The wheel slices to paint, in order. Each run reaches forward under half
 * of the next run, which is painted later and starts exactly at the border,
 * so every run shows exactly over its own slice while anti-aliased borders
 * sit on solid colour. The last run reaches past 12 o'clock over the first,
 * so the first is painted once more, exactly, on top.
 */
export function wheelPieces(colours: readonly string[]): Piece[] {
  const all = runs(colours);
  const n = colours.length;
  const pieces = all.map((run, index) => {
    const next = all[(index + 1) % all.length] ?? run;
    return {
      start: run.first / n,
      end: (run.first + run.length) / n + next.length / n / 2,
      colour: run.colour,
    };
  });
  const first = all[0];
  if (first !== undefined && all.length > 1) {
    pieces.push({ start: 0, end: first.length / n, colour: first.colour });
  }
  return pieces;
}

/**
 * The discs to paint for rings, in order: each run of equal colours is a
 * disc out to its outer edge (a fraction of the radius), outermost first,
 * so every ring is what shows of its disc and its anti-aliased border sits
 * on the solid disc outside it. With `equalArea` a disc holding a share of
 * the stripes reaches the square root of that share, so every ring covers
 * the same area, as core's.
 */
export function ringDiscs(
  colours: readonly string[],
  equalArea = false,
): { radius: number; colour: string }[] {
  const n = colours.length;
  return runs(colours)
    .reverse()
    .map((run) => {
      const share = (run.first + run.length) / n;
      return { radius: equalArea ? Math.sqrt(share) : share, colour: run.colour };
    });
}

/**
 * The pieces of a spiral's band to paint, in order, with `start` and `end`
 * as shares of its length. Each run reaches on under half of the next run,
 * which is painted later and starts exactly at the border, as in a wheel;
 * the last run ends at the band's end.
 */
export function bandPieces(colours: readonly string[]): Piece[] {
  const all = runs(colours);
  const n = colours.length;
  return all.map((run, index) => {
    const next = all[index + 1];
    return {
      start: run.first / n,
      end: (run.first + run.length) / n + (next === undefined ? 0 : next.length / n / 2),
      colour: run.colour,
    };
  });
}

/**
 * How far along a band of `turns` turns, in turns, `share` of its length
 * lies: the band's length up to turn t grows as t × (t + 1).
 */
export function turnOfShare(share: number, turns: number): number {
  const total = turns * (turns + 1);
  return (Math.sqrt(1 + 4 * share * total) - 1) / 2;
}

/** Converts `#rrggbb` to RGB bytes. */
export function parseHex(colour: string): [number, number, number] {
  const value = Number.parseInt(colour.slice(1), 16);
  return [(value >> 16) & 0xff, (value >> 8) & 0xff, value & 0xff];
}

/** The lowest skyline bar, as a share of the full height, as in core. */
export const SKYLINE_FLOOR = 0.03;

/** sRGB channel (0 to 255) to linear light, as core decodes it. */
function linear(channel: number): number {
  const encoded = channel / 255;
  return encoded <= 0.04045 ? encoded / 12.92 : ((encoded + 0.055) / 1.055) ** 2.4;
}

/** The Oklab lightness of `#rrggbb`, 0 (black) to 1 (white), as in core. */
export function lightness(colour: string): number {
  const [r, g, b] = parseHex(colour).map(linear) as [number, number, number];
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  return 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s;
}

/**
 * Each stripe's bar in a skyline, as a share of the full height: its
 * lightness placed between the 2nd and 98th percentiles of them all
 * (nearest rank), from `SKYLINE_FLOOR` to 1, as core's `Heights`. All full
 * height when every stripe is equally light.
 */
export function skylineHeights(colours: readonly string[]): number[] {
  const light = colours.map(lightness);
  const sorted = [...light].sort((a, b) => a - b);
  const percentile = (share: number): number =>
    sorted[Math.round(share * Math.max(0, sorted.length - 1))] ?? 0;
  const darkest = percentile(0.02);
  const range = percentile(0.98) - darkest;
  return light.map((value) =>
    range > 0
      ? SKYLINE_FLOOR + (1 - SKYLINE_FLOOR) * Math.min(1, Math.max(0, (value - darkest) / range))
      : 1,
  );
}

/**
 * Draws `colours` as a skyline filling the canvas: each column shows the
 * stripe a strip would, as a bar of its height standing on the bottom edge,
 * or centred on the middle line when `mirrored` (a waveform). A bar's end
 * inside a pixel is drawn partly transparent, so tops are smooth.
 */
export function drawSkyline(
  context: CanvasRenderingContext2D,
  colours: readonly string[],
  mirrored: boolean,
): void {
  const { width, height } = context.canvas;
  context.clearRect(0, 0, width, height);
  if (colours.length === 0 || width === 0 || height === 0) {
    return;
  }
  const image = context.createImageData(width, height);
  const parsed = colours.map(parseHex);
  const heights = skylineHeights(colours);
  for (let x = 0; x < width; x += 1) {
    const stripe = stripeForColumn(x, width, colours.length);
    const [r, g, b] = parsed[stripe] ?? [0, 0, 0];
    const bar = (heights[stripe] ?? 1) * height;
    const top = mirrored ? (height - bar) / 2 : height - bar;
    const bottom = top + bar;
    for (let y = Math.max(0, Math.floor(top)); y < Math.min(height, Math.ceil(bottom)); y += 1) {
      const cover = Math.min(y + 1, bottom) - Math.max(y, top);
      image.data.set([r, g, b, Math.round(cover * 255)], (y * width + x) * 4);
    }
  }
  context.putImageData(image, 0, 0);
}

/** A sunburst ray to paint: a slice, `reach` of the way from hole to rim. */
export interface Ray extends Piece {
  reach: number;
}

/**
 * The rays to paint for a sunburst, in order, as the SVG draws them: each
 * run exactly, then a sliver under the first half of the next run, only as
 * long as the shorter of the two, so it never shows past the next ray's tip;
 * the next run is painted after it, exactly. The last run's sliver passes 12
 * o'clock, so the first run is painted once more.
 */
export function sunburstRays(colours: readonly string[]): Ray[] {
  const all = runs(colours);
  const n = colours.length;
  const heights = skylineHeights(colours);
  const reach = (run: Run): number => heights[run.first] ?? 1;
  const rays = all.flatMap((run, index) => {
    const next = all[(index + 1) % all.length] ?? run;
    const end = (run.first + run.length) / n;
    return [
      { start: run.first / n, end, reach: reach(run), colour: run.colour },
      {
        start: end,
        end: end + next.length / n / 2,
        reach: Math.min(reach(run), reach(next)),
        colour: run.colour,
      },
    ];
  });
  const first = all[0];
  if (first !== undefined) {
    rays.push({ start: 0, end: first.length / n, reach: reach(first), colour: first.colour });
  }
  return rays;
}

/**
 * Draws `colours` as a sunburst centred on the canvas, as large as fits,
 * with a hole of `hole` percent of the diameter: a ray per stripe, clockwise
 * from 12 o'clock, as far from the hole as the stripe is light (see
 * `skylineHeights`). The rest stays transparent.
 */
export function drawSunburst(
  context: CanvasRenderingContext2D,
  colours: readonly string[],
  hole: number,
): void {
  const { width, height } = context.canvas;
  context.clearRect(0, 0, width, height);
  const x = width / 2;
  const y = height / 2;
  const outer = Math.min(width, height) / 2;
  const inner = (outer * hole) / 100;
  const angle = (turn: number): number => (turn - 0.25) * 2 * Math.PI;
  for (const ray of sunburstRays(colours)) {
    context.beginPath();
    context.arc(x, y, inner + ray.reach * (outer - inner), angle(ray.start), angle(ray.end));
    context.arc(x, y, inner, angle(ray.end), angle(ray.start), true);
    context.closePath();
    context.fillStyle = ray.colour;
    context.fill("evenodd");
  }
}

/**
 * Draws `colours` as a vertical strip filling the canvas, one above the
 * other from the top, crisp at every row: row `y` shows the stripe a strip's
 * column would (see `stripeForColumn`).
 */
export function drawVerticalStrip(
  context: CanvasRenderingContext2D,
  colours: readonly string[],
): void {
  const { width, height } = context.canvas;
  if (colours.length === 0 || width === 0 || height === 0) {
    return;
  }
  const image = context.createImageData(width, height);
  const parsed = colours.map(parseHex);
  for (let y = 0; y < height; y += 1) {
    const [r, g, b] = parsed[stripeForColumn(y, height, colours.length)] ?? [0, 0, 0];
    for (let x = 0; x < width; x += 1) {
      image.data.set([r, g, b, 255], (y * width + x) * 4);
    }
  }
  context.putImageData(image, 0, 0);
}

/** Draws `colours` as a strip filling the canvas, crisp at every column. */
export function drawStrip(context: CanvasRenderingContext2D, colours: readonly string[]): void {
  const { width, height } = context.canvas;
  if (colours.length === 0 || width === 0 || height === 0) {
    return;
  }
  const image = context.createImageData(width, height);
  const row = new Uint8ClampedArray(width * 4);
  const parsed = colours.map(parseHex);
  for (let x = 0; x < width; x += 1) {
    const [r, g, b] = parsed[stripeForColumn(x, width, colours.length)] ?? [0, 0, 0];
    row.set([r, g, b, 255], x * 4);
  }
  for (let y = 0; y < height; y += 1) {
    image.data.set(row, y * width * 4);
  }
  context.putImageData(image, 0, 0);
}

/**
 * Draws `colours` as a wheel centred on the canvas, as large as fits, with a
 * hole of `hole` percent of the diameter. The rest stays transparent.
 */
export function drawWheel(
  context: CanvasRenderingContext2D,
  colours: readonly string[],
  hole: number,
): void {
  const { width, height } = context.canvas;
  context.clearRect(0, 0, width, height);
  if (colours.length === 0) {
    return;
  }
  const x = width / 2;
  const y = height / 2;
  const outer = Math.min(width, height) / 2;
  const inner = (outer * hole) / 100;
  // Canvas angles start at 3 o'clock; turns start at 12.
  const angle = (turn: number): number => (turn - 0.25) * 2 * Math.PI;
  // A single colour is one piece reaching more than a whole turn, which
  // canvas draws as a full circle.
  for (const piece of wheelPieces(colours)) {
    context.beginPath();
    context.arc(x, y, outer, angle(piece.start), angle(piece.end));
    context.arc(x, y, inner, angle(piece.end), angle(piece.start), true);
    context.closePath();
    context.fillStyle = piece.colour;
    context.fill("evenodd");
  }
}

/**
 * Draws `colours` as rings centred on the canvas, as large as fits, the
 * first stripe in the middle: of equal width, or of equal area. The rest
 * stays transparent.
 */
export function drawRings(
  context: CanvasRenderingContext2D,
  colours: readonly string[],
  equalArea = false,
): void {
  const { width, height } = context.canvas;
  context.clearRect(0, 0, width, height);
  const outer = Math.min(width, height) / 2;
  for (const disc of ringDiscs(colours, equalArea)) {
    context.beginPath();
    context.arc(width / 2, height / 2, outer * disc.radius, 0, 2 * Math.PI);
    context.fillStyle = disc.colour;
    context.fill();
  }
}

/**
 * Draws `colours` as nested frames in the canvas's shape, filling it, the
 * first stripe in the middle: each run of equal colours is a rectangle out
 * to its outer edge, outermost first, as the SVG's (see `ringDiscs`).
 */
export function drawSquares(context: CanvasRenderingContext2D, colours: readonly string[]): void {
  const { width, height } = context.canvas;
  context.clearRect(0, 0, width, height);
  for (const frame of ringDiscs(colours)) {
    const [frameWidth, frameHeight] = [width * frame.radius, height * frame.radius];
    context.fillStyle = frame.colour;
    context.fillRect((width - frameWidth) / 2, (height - frameHeight) / 2, frameWidth, frameHeight);
  }
}

/**
 * Draws `colours` as a spiral of `turns` turns centred on the canvas, as
 * large as fits, from the middle at 12 o'clock clockwise outward, with a
 * gap between coils. The rest stays transparent.
 */
export function drawSpiral(
  context: CanvasRenderingContext2D,
  colours: readonly string[],
  turns: number,
): void {
  const { width, height } = context.canvas;
  context.clearRect(0, 0, width, height);
  const pitch = Math.min(width, height) / 2 / (turns + 1);
  const point = (turn: number, across: number): [number, number] => {
    const radius = pitch * (turn + SPIRAL_GAP / 2 + across * (1 - SPIRAL_GAP));
    const angle = turn * 2 * Math.PI;
    return [width / 2 + radius * Math.sin(angle), height / 2 - radius * Math.cos(angle)];
  };
  for (const piece of bandPieces(colours)) {
    const start = turnOfShare(piece.start, turns);
    const end = turnOfShare(piece.end, turns);
    const steps = Math.max(1, Math.ceil((end - start) * SPIRAL_STEPS_PER_TURN));
    const at = (step: number): number => start + ((end - start) * step) / steps;
    context.beginPath();
    context.moveTo(...point(start, 1));
    for (let step = 1; step <= steps; step += 1) {
      context.lineTo(...point(at(step), 1));
    }
    for (let step = steps; step >= 0; step -= 1) {
      context.lineTo(...point(at(step), 0));
    }
    context.closePath();
    context.fillStyle = piece.colour;
    context.fill();
  }
}

/**
 * A grid's rows for a film `durationMs` long in rows of `rowSeconds`: how
 * many there are, and the film's length in rows (a film of unknown length
 * fills one row).
 */
export function gridRows(
  durationMs: number,
  rowSeconds: number,
): { rows: number; filmRows: number } {
  const filmRows = durationMs > 0 ? durationMs / (rowSeconds * 1000) : 1;
  return { rows: Math.max(1, Math.ceil(filmRows)), filmRows };
}

/**
 * Draws `colours` as a grid filling the canvas: the film in rows of
 * `rowSeconds`, left to right and top to bottom, with a gap between rows.
 * Each run of colours is a rectangle in every row its stretch reaches,
 * reaching on under half of the next within a row, as in the SVG.
 */
export function drawGrid(
  context: CanvasRenderingContext2D,
  colours: readonly string[],
  durationMs: number,
  rowSeconds: number,
): void {
  const { width, height } = context.canvas;
  context.clearRect(0, 0, width, height);
  const { rows, filmRows } = gridRows(durationMs, rowSeconds);
  const pitch = height / (rows - GRID_GAP);
  const pieces = bandPieces(colours);
  for (let row = 0; row < rows; row += 1) {
    const rowStart = row / filmRows;
    const rowEnd = Math.min(1, (row + 1) / filmRows);
    const x = (share: number): number => (share * filmRows - row) * width;
    pieces.forEach((piece, index) => {
      const ownEnd = pieces[index + 1]?.start ?? 1;
      if (piece.start < rowEnd && ownEnd > rowStart) {
        const left = x(Math.max(piece.start, rowStart));
        const right = x(Math.min(piece.end, rowEnd));
        context.fillStyle = piece.colour;
        context.fillRect(left, row * pitch, right - left, pitch * (1 - GRID_GAP));
      }
    });
  }
}

/** Draws `colours` in `layout`. */
export function draw(
  context: CanvasRenderingContext2D,
  colours: readonly string[],
  layout: Layout,
  shape: Shape,
): void {
  switch (layout) {
    case "wheel":
      drawWheel(context, colours, shape.hole);
      break;
    case "spiral":
      drawSpiral(context, colours, shape.turns);
      break;
    case "grid":
      drawGrid(context, colours, shape.durationMs, shape.rowSeconds);
      break;
    case "rings":
      drawRings(context, colours, shape.equalArea);
      break;
    case "rings-in":
      drawRings(context, [...colours].reverse(), shape.equalArea);
      break;
    case "squares":
      drawSquares(context, colours);
      break;
    case "squares-in":
      drawSquares(context, [...colours].reverse());
      break;
    case "skyline":
      drawSkyline(context, colours, false);
      break;
    case "waveform":
      drawSkyline(context, colours, true);
      break;
    case "sunburst":
      drawSunburst(context, colours, shape.hole);
      break;
    case "strip":
      drawStrip(context, colours);
      break;
    case "strip-vertical":
      drawVerticalStrip(context, colours);
      break;
  }
}
