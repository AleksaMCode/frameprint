// The splash from index.html, played in Chromium with its real styles.

import { afterEach, describe, expect, it, vi } from "vitest";
import html from "../index.html?raw";
import "./splash.css";
import { FADE_MS, HOLD_MS, LATEST_MS, STILL_MS, playSplash } from "./splash";

/** Puts a fresh copy of index.html's splash on the page and returns it. */
function addSplash(): HTMLElement {
  const page = new DOMParser().parseFromString(html, "text/html");
  const splash = page.getElementById("splash");
  if (splash === null) {
    throw new Error("index.html has no splash");
  }
  return document.body.appendChild(document.importNode(splash, true));
}

/** Milliseconds since `start`. */
function since(start: number): number {
  return performance.now() - start;
}

afterEach(() => {
  vi.useRealTimers();
  document.getElementById("splash")?.remove();
});

describe("the splash", () => {
  it("builds the icon, then fades away by itself", async () => {
    const splash = addSplash();
    const start = performance.now();
    await playSplash(splash, false);
    expect(splash.classList.contains("playing")).toBe(true);
    expect(splash.isConnected).toBe(false);
    // The name is in by 1.45 s; then it holds and fades.
    const expected = 1450 + HOLD_MS + FADE_MS;
    expect(since(start)).toBeGreaterThan(expected - 100);
    expect(since(start)).toBeLessThan(expected + 500);
  });

  it("ends looking exactly like the icon", async () => {
    const splash = addSplash();
    void playSplash(splash, false);
    await new Promise((resolve) => setTimeout(resolve, 1500));
    for (const part of splash.querySelectorAll(
      ".splash-stripe, .splash-band, .splash-outline, .splash-name",
    )) {
      const style = getComputedStyle(part);
      const name = part.getAttribute("class") ?? "";
      expect(style.opacity, name).toBe("1");
      // Unmoved and unscaled, however the browser writes it.
      const transform = style.transform === "none" ? "" : style.transform;
      expect(new DOMMatrix(transform).isIdentity, `${name}: ${style.transform}`).toBe(true);
    }
  });

  it("is skipped by a click or a key press", async () => {
    for (const skip of [
      (splash: HTMLElement) => splash.dispatchEvent(new PointerEvent("pointerdown")),
      () => window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })),
    ]) {
      const splash = addSplash();
      const start = performance.now();
      const gone = playSplash(splash, false);
      skip(splash);
      expect(splash.classList.contains("leaving")).toBe(true);
      await gone;
      expect(splash.isConnected).toBe(false);
      expect(since(start)).toBeLessThan(FADE_MS + 200);
    }
  });

  it("shows the finished icon briefly when motion is turned down", async () => {
    const splash = addSplash();
    const start = performance.now();
    const gone = playSplash(splash, true);
    expect(splash.classList.contains("still")).toBe(true);
    expect(splash.classList.contains("playing")).toBe(false);
    for (const part of splash.querySelectorAll(".splash-stripe, .splash-band, .splash-name")) {
      expect(getComputedStyle(part).opacity).toBe("1");
    }
    await gone;
    expect(since(start)).toBeGreaterThan(STILL_MS + FADE_MS - 50);
    expect(since(start)).toBeLessThan(STILL_MS + FADE_MS + 400);
  });

  it("goes after a few seconds even when no animation ever ends", async () => {
    vi.useFakeTimers();
    const splash = addSplash();
    // Without the name, the animation the splash waits for never runs.
    splash.querySelector(".splash-name")?.remove();
    const gone = playSplash(splash, false);
    vi.advanceTimersByTime(LATEST_MS - 1);
    expect(splash.classList.contains("leaving")).toBe(false);
    vi.advanceTimersByTime(1);
    expect(splash.classList.contains("leaving")).toBe(true);
    vi.advanceTimersByTime(FADE_MS);
    await gone;
    expect(splash.isConnected).toBe(false);
  });

  it("does nothing when the page has no splash", async () => {
    await expect(playSplash(null)).resolves.toBeUndefined();
  });
});
