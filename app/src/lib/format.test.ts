import { describe, expect, it } from "vitest";
import {
  fileName,
  formatDuration,
  isTimeOrEmpty,
  parseTime,
  percent,
  saveName,
  splitAuthor,
  uprightLabel,
} from "./format";

describe("formatDuration", () => {
  it("shows minutes and seconds, and hours when needed", () => {
    expect(formatDuration(0)).toBe("0:00");
    expect(formatDuration(65_400)).toBe("1:05");
    expect(formatDuration(7_200_500)).toBe("2:00:01");
    expect(formatDuration(3_599_499)).toBe("59:59");
  });
});

describe("parseTime", () => {
  it("reads clocks, units and seconds, as the Rust side does", () => {
    const cases: [string, number][] = [
      ["1:23:45", 5_025_000],
      ["83:45", 5_025_000],
      ["0:05.5", 5500],
      ["2:27:59.25", 8_879_250],
      ["1h23m45s", 5_025_000],
      ["1h", 3_600_000],
      ["5m", 300_000],
      ["90s", 90_000],
      ["2.5s", 2500],
      ["1m0.125s", 60_125],
      ["90", 90_000],
      ["0.001", 1],
      [" 12 ", 12_000],
      ["1H30M", 5_400_000],
    ];
    for (const [text, ms] of cases) {
      expect(parseTime(text), text).toEqual({ fromEnd: false, ms });
    }
    expect(parseTime("-5s")).toEqual({ fromEnd: true, ms: 5000 });
    expect(parseTime("-0:30")).toEqual({ fromEnd: true, ms: 30_000 });
  });

  it("refuses what the Rust side refuses", () => {
    for (const text of [
      "",
      "-",
      "abc",
      "1:2:3:4",
      "1:60:00",
      "1:00:60",
      "0:61",
      "1.5m",
      "5s5m",
      "5m5m",
      "5x",
      "1.",
      ".5",
      "1.2345",
      ":30",
      "1::30",
      "--5s",
      "5 s",
      "s",
    ]) {
      expect(parseTime(text), text).toBeNull();
    }
  });

  it("lets an empty field through", () => {
    expect(isTimeOrEmpty("")).toBe(true);
    expect(isTimeOrEmpty("  ")).toBe(true);
    expect(isTimeOrEmpty("-5s")).toBe(true);
    expect(isTimeOrEmpty("soon")).toBe(false);
  });
});

describe("percent", () => {
  it("is a whole number from 0 to 100", () => {
    expect(percent(0, 200)).toBe(0);
    expect(percent(199, 200)).toBe(99);
    expect(percent(250, 200)).toBe(100);
    expect(percent(5, 0)).toBe(100);
  });
});

describe("file names", () => {
  it("handles both separators", () => {
    expect(fileName("C:\\films\\Heat.mkv")).toBe("Heat.mkv");
    expect(fileName("/home/me/Heat (1995).mp4")).toBe("Heat (1995).mp4");
    expect(fileName("Heat.mkv")).toBe("Heat.mkv");
  });

  it("swaps the extension for saving", () => {
    expect(saveName("C:\\films\\Heat.mkv", "png")).toBe("Heat.png");
    expect(saveName("/films/my.film.mp4", "svg")).toBe("my.film.svg");
    expect(saveName("/films/noext", "json")).toBe("noext.json");
    expect(saveName("/films/.hidden", "png")).toBe(".hidden.png");
  });
});

describe("splitAuthor", () => {
  it("separates the name and the e-mail address", () => {
    expect(splitAuthor("Aleksa Majkić <aleksamcode@gmail.com>")).toEqual({
      name: "Aleksa Majkić",
      email: "aleksamcode@gmail.com",
    });
  });

  it("keeps a name without an address as it is", () => {
    expect(splitAuthor("  Aleksa Majkić ")).toEqual({ name: "Aleksa Majkić", email: null });
    expect(splitAuthor("Broken <address")).toEqual({ name: "Broken <address", email: null });
  });
});

describe("uprightLabel", () => {
  it("turns a landscape size upright and leaves the rest", () => {
    expect(uprightLabel("HD · 1920 × 1080")).toBe("HD · 1080 × 1920");
    expect(uprightLabel("4K · 3840 × 2160")).toBe("4K · 2160 × 3840");
    expect(uprightLabel("Square · 1080 × 1080")).toBe("Square · 1080 × 1080");
    expect(uprightLabel("A3 print · 300 DPI")).toBe("A3 print · 300 DPI");
  });
});
