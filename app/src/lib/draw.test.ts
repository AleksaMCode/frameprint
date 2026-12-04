import { describe, expect, it } from "vitest";
import {
  bandPieces,
  gridRows,
  lightness,
  parseHex,
  ringDiscs,
  runs,
  SKYLINE_FLOOR,
  skylineHeights,
  stripeForColumn,
  sunburstRays,
  turnOfShare,
  wheelPieces,
  type Piece,
} from "./draw";

const RED = "#ff0000";
const GREEN = "#00ff00";
const BLUE = "#0000ff";

/** The colour seen at `turn` when `pieces` are painted in order. */
function visible(pieces: readonly Piece[], turn: number): string | undefined {
  return pieces
    .toReversed()
    .find(({ start, end }) => [turn - 1, turn, turn + 1].some((t) => start < t && t < end))?.colour;
}

const sequences: string[][] = [
  [RED, BLUE],
  [RED, GREEN, BLUE, BLUE],
  [BLUE, RED, RED, RED, RED],
  [...Array<string>(9).fill(RED), BLUE],
  Array.from({ length: 50 }, (_, i) => [RED, GREEN, BLUE][Math.floor(i / 3) % 3] ?? RED),
];

describe("runs", () => {
  it("merges equal neighbours", () => {
    expect(runs([RED, RED, BLUE, RED])).toEqual([
      { first: 0, length: 2, colour: RED },
      { first: 2, length: 1, colour: BLUE },
      { first: 3, length: 1, colour: RED },
    ]);
    expect(runs([])).toEqual([]);
  });
});

describe("stripeForColumn", () => {
  it("stretches and samples like the PNG", () => {
    const columns = (width: number, count: number): number[] =>
      Array.from({ length: width }, (_, x) => stripeForColumn(x, width, count));
    expect(columns(8, 2)).toEqual([0, 0, 0, 0, 1, 1, 1, 1]);
    expect(columns(7, 3)).toEqual([0, 0, 0, 1, 1, 2, 2]);
    expect(columns(3, 6)).toEqual([0, 2, 4]);
  });
});

describe("wheelPieces", () => {
  it("shows every stripe exactly over its own slice", () => {
    for (const colours of sequences) {
      const pieces = wheelPieces(colours);
      const samples = colours.length * 40;
      for (let j = 0; j < samples; j += 1) {
        const turn = (j + 0.5) / samples;
        expect(visible(pieces, turn), `${colours.join()} at ${turn}`).toBe(
          colours[Math.floor((j * colours.length) / samples)],
        );
      }
    }
  });

  it("puts solid colour under every border", () => {
    for (const colours of sequences) {
      const pieces = wheelPieces(colours);
      for (const run of runs(colours)) {
        const border = run.first / colours.length;
        const top = pieces.findLastIndex(({ start, end }) =>
          [border, border + 1].some(
            (t) => Math.abs(start - t) < 1e-12 || Math.abs(end - t) < 1e-12,
          ),
        );
        const below = pieces
          .slice(0, top)
          .some(({ start, end }) =>
            [border - 1, border, border + 1].some((t) => start < t && t < end),
          );
        expect(below, `${colours.join()} at ${border}`).toBe(true);
      }
    }
  });

  it("matches the SVG pieces for a known wheel", () => {
    expect(wheelPieces([RED, GREEN, BLUE, BLUE])).toEqual([
      { start: 0, end: 0.375, colour: RED },
      { start: 0.25, end: 0.75, colour: GREEN },
      { start: 0.5, end: 1.125, colour: BLUE },
      { start: 0, end: 0.25, colour: RED },
    ]);
  });

  it("draws a single colour as one piece reaching all the way round", () => {
    expect(wheelPieces([RED, RED])).toEqual([{ start: 0, end: 1.5, colour: RED }]);
  });
});

describe("ringDiscs", () => {
  it("matches the SVG discs for known rings", () => {
    expect(ringDiscs([RED, GREEN, GREEN, BLUE])).toEqual([
      { radius: 1, colour: BLUE },
      { radius: 0.75, colour: GREEN },
      { radius: 0.25, colour: RED },
    ]);
    expect(ringDiscs([RED, RED])).toEqual([{ radius: 1, colour: RED }]);
    expect(ringDiscs([])).toEqual([]);
  });

  it("reaches the square root of each share for rings of equal area", () => {
    // As core's SVG: √¾ and √¼ of the radius.
    expect(ringDiscs([RED, GREEN, GREEN, BLUE], true)).toEqual([
      { radius: 1, colour: BLUE },
      { radius: Math.sqrt(0.75), colour: GREEN },
      { radius: 0.5, colour: RED },
    ]);
    // Every ring then covers the same area: π(r₂² − r₁²) is the same.
    const radii = ringDiscs([RED, GREEN, BLUE, RED, GREEN], true)
      .map((disc) => disc.radius)
      .reverse();
    const areas = radii.map((radius, i) => radius ** 2 - (radii[i - 1] ?? 0) ** 2);
    for (const area of areas) {
      expect(area).toBeCloseTo(0.2, 12);
    }
  });

  it("shows every stripe exactly over its own ring, from the centre out", () => {
    for (const colours of sequences) {
      const discs = ringDiscs(colours);
      const samples = colours.length * 40;
      for (let j = 0; j < samples; j += 1) {
        const radius = (j + 0.5) / samples;
        const seen = discs.toReversed().find((disc) => radius < disc.radius)?.colour;
        expect(seen, `${colours.join()} at ${radius}`).toBe(
          colours[Math.floor((j * colours.length) / samples)],
        );
      }
    }
  });
});

describe("bandPieces", () => {
  it("matches the SVG pieces for a known spiral", () => {
    expect(bandPieces([RED, GREEN, GREEN, BLUE])).toEqual([
      { start: 0, end: 0.5, colour: RED },
      { start: 0.25, end: 0.875, colour: GREEN },
      { start: 0.75, end: 1, colour: BLUE },
    ]);
    expect(bandPieces([RED, RED])).toEqual([{ start: 0, end: 1, colour: RED }]);
  });

  it("shows every stripe exactly over its own length of band", () => {
    for (const colours of sequences) {
      const pieces = bandPieces(colours);
      const samples = colours.length * 40;
      for (let j = 0; j < samples; j += 1) {
        const share = (j + 0.5) / samples;
        const seen = pieces.toReversed().find(({ start, end }) => start < share && share < end);
        expect(seen?.colour, `${colours.join()} at ${share}`).toBe(
          colours[Math.floor((j * colours.length) / samples)],
        );
      }
    }
  });
});

describe("gridRows", () => {
  it("follows the film's length, like the saved files", () => {
    // A 2-hour film in 5-minute rows: 24 full rows.
    expect(gridRows(7_200_000, 300)).toEqual({ rows: 24, filmRows: 24 });
    // A minute longer: a 25th row, a fifth filled.
    const longer = gridRows(7_260_000, 300);
    expect(longer.rows).toBe(25);
    expect(longer.filmRows).toBeCloseTo(24.2, 12);
    // Unknown length, or shorter than a row: one row.
    expect(gridRows(0, 300)).toEqual({ rows: 1, filmRows: 1 });
    expect(gridRows(1000, 300).rows).toBe(1);
  });
});

describe("turnOfShare", () => {
  it("undoes the band's length up to a turn, t × (t + 1)", () => {
    expect(turnOfShare(0, 4)).toBe(0);
    expect(turnOfShare(1, 4)).toBeCloseTo(4, 12);
    expect(turnOfShare(0.1, 4)).toBeCloseTo(1, 12);
    expect(turnOfShare(0.5, 2)).toBeCloseTo((Math.sqrt(13) - 1) / 2, 12);
  });
});

describe("parseHex", () => {
  it("reads #rrggbb", () => {
    expect(parseHex("#ff8000")).toEqual([255, 128, 0]);
    expect(parseHex("#000000")).toEqual([0, 0, 0]);
  });
});

describe("lightness", () => {
  it("is Oklab lightness, as core computes it", () => {
    expect(lightness("#000000")).toBe(0);
    expect(lightness("#ffffff")).toBeCloseTo(1, 6);
    // Values from core's Srgb8::to_oklab.
    expect(lightness("#ff0000")).toBeCloseTo(0.627955, 5);
    expect(lightness("#0000ff")).toBeCloseTo(0.452014, 5);
    expect(lightness("#010203")).toBeCloseTo(0.082309, 5);
  });
});

describe("skylineHeights", () => {
  it("spans the floor to the top between the darkest and brightest", () => {
    const [black, grey, white] = skylineHeights(["#000000", "#777777", "#ffffff"]);
    expect(black).toBeCloseTo(SKYLINE_FLOOR, 9);
    expect(white).toBeCloseTo(1, 9);
    expect(grey).toBeCloseTo(SKYLINE_FLOOR + (1 - SKYLINE_FLOOR) * lightness("#777777"), 6);
  });

  it("is scaled to the film, not to black and white", () => {
    expect(skylineHeights(["#141414", "#3c3c3c", "#141414"])).toEqual([
      SKYLINE_FLOOR,
      1,
      SKYLINE_FLOOR,
    ]);
  });

  it("keeps a flash from flattening the rest", () => {
    const colours: string[] = Array.from({ length: 99 }, (_, i) =>
      i % 2 === 0 ? "#000000" : "#777777",
    );
    colours.push("#ffffff");
    const heights = skylineHeights(colours);
    expect([heights[0], heights[1], heights[99]]).toEqual([SKYLINE_FLOOR, 1, 1]);
  });

  it("makes equally light stripes full height", () => {
    expect(skylineHeights(["#ff0000", "#ff0000"])).toEqual([1, 1]);
    expect(skylineHeights([])).toEqual([]);
  });
});

describe("sunburstRays", () => {
  it("draws each run, a sliver under the next as long as the shorter, then the first again", () => {
    const [white, black] = ["#ffffff", "#000000"];
    expect(sunburstRays([white, white, black, black])).toEqual([
      { start: 0, end: 0.5, reach: 1, colour: white },
      { start: 0.5, end: 0.75, reach: SKYLINE_FLOOR, colour: white },
      { start: 0.5, end: 1, reach: SKYLINE_FLOOR, colour: black },
      { start: 1, end: 1.25, reach: SKYLINE_FLOOR, colour: black },
      { start: 0, end: 0.5, reach: 1, colour: white },
    ]);
  });

  it("makes one colour a whole circle, and nothing of no colours", () => {
    const rays = sunburstRays(["#ff0000", "#ff0000"]);
    expect(rays[0]).toEqual({ start: 0, end: 1, reach: 1, colour: "#ff0000" });
    expect(sunburstRays([])).toEqual([]);
  });
});
