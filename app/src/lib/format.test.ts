import { describe, expect, it } from "vitest";
import { fileName, formatDuration, percent, saveName, splitAuthor } from "./format";

describe("formatDuration", () => {
  it("shows minutes and seconds, and hours when needed", () => {
    expect(formatDuration(0)).toBe("0:00");
    expect(formatDuration(65_400)).toBe("1:05");
    expect(formatDuration(7_200_500)).toBe("2:00:01");
    expect(formatDuration(3_599_499)).toBe("59:59");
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
