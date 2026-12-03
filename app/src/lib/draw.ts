// Drawing a barcode preview on a canvas, matching the saved PNG and SVG:
// strip column x shows stripe floor(x × n / width); wheel slice i covers
// i / n to (i + 1) / n of a turn, clockwise from 12 o'clock; ring i covers
// i / n to (i + 1) / n of the radius, from the centre outward (or, for
// rings-in, from the rim inward).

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

export type Layout = "strip" | "wheel" | "rings" | "rings-in";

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
 * on the solid disc outside it.
 */
export function ringDiscs(colours: readonly string[]): { radius: number; colour: string }[] {
  const n = colours.length;
  return runs(colours)
    .reverse()
    .map((run) => ({ radius: (run.first + run.length) / n, colour: run.colour }));
}

/** Converts `#rrggbb` to RGB bytes. */
export function parseHex(colour: string): [number, number, number] {
  const value = Number.parseInt(colour.slice(1), 16);
  return [(value >> 16) & 0xff, (value >> 8) & 0xff, value & 0xff];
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
 * Draws `colours` as rings of equal width centred on the canvas, as large
 * as fits, the first stripe in the middle. The rest stays transparent.
 */
export function drawRings(context: CanvasRenderingContext2D, colours: readonly string[]): void {
  const { width, height } = context.canvas;
  context.clearRect(0, 0, width, height);
  const outer = Math.min(width, height) / 2;
  for (const disc of ringDiscs(colours)) {
    context.beginPath();
    context.arc(width / 2, height / 2, outer * disc.radius, 0, 2 * Math.PI);
    context.fillStyle = disc.colour;
    context.fill();
  }
}

/** Draws `colours` in `layout`. */
export function draw(
  context: CanvasRenderingContext2D,
  colours: readonly string[],
  layout: Layout,
  hole: number,
): void {
  switch (layout) {
    case "wheel":
      drawWheel(context, colours, hole);
      break;
    case "rings":
      drawRings(context, colours);
      break;
    case "rings-in":
      drawRings(context, [...colours].reverse());
      break;
    case "strip":
      drawStrip(context, colours);
      break;
  }
}
