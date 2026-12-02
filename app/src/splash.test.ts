// The splash in index.html is a copy of resources/icon.svg cut into parts
// that move. These tests keep the two the same, so a change to the icon
// cannot leave the splash showing the old one.

import { describe, expect, it } from "vitest";
import html from "../index.html?raw";
import icon from "../../resources/icon.svg?raw";

/** Every `<rect …>` tag in `text`, as its attributes. */
function rects(text: string): Record<string, string>[] {
  return [...text.matchAll(/<rect\b([^>]*)>/g)].map(([, attributes = ""]) =>
    Object.fromEntries(
      [...attributes.matchAll(/([\w-]+)="([^"]*)"/g)].map(([, name = "", value = ""]) => [
        name,
        value,
      ]),
    ),
  );
}

/** The splash's own markup. */
const splash = /<div id="splash"[\s\S]*?<\/svg>[\s\S]*?<\/div>/.exec(html)?.[0] ?? "";

/** The stripes (26 units tall) as `x fill`, left to right. */
function stripes(text: string): string[] {
  return rects(text)
    .filter((rect) => rect.height === "26" && rect.fill !== undefined)
    .map((rect) => `${rect.x ?? ""} ${rect.fill ?? ""}`);
}

/** The sprocket holes as `x,y fill`. */
function holes(text: string, fill: string): string[] {
  return rects(text)
    .filter((rect) => rect.width === "6" && rect.height === "5")
    .map((rect) => `${rect.x ?? ""},${rect.y ?? ""} ${fill}`);
}

describe("the splash", () => {
  it("is in the page", () => {
    expect(splash).toContain('class="splash-name">frameprint</p>');
  });

  it("has the icon's stripes, in the same places and colours", () => {
    const icons = stripes(icon);
    expect(icons).toHaveLength(13);
    expect(stripes(splash)).toEqual(icons);
  });

  it("has the icon's frame, sprocket holes and outline", () => {
    const frame = rects(icon).find((rect) => rect.stroke !== undefined);
    expect(frame).toBeDefined();
    const outline = rects(splash).find((rect) => rect.class === "splash-outline");
    // Same shape and outline; the splash draws the fill in parts.
    for (const name of ["x", "y", "width", "height", "rx", "stroke", "stroke-width"]) {
      expect(outline?.[name], name).toBe(frame?.[name]);
    }
    const parts = rects(splash).filter((rect) => rect.width === "59" && rect.fill !== "none");
    expect(parts.length).toBeGreaterThan(0);
    expect(new Set(parts.map((rect) => rect.fill))).toEqual(new Set([frame?.fill]));

    const holeFill = (text: string): string | undefined =>
      /<g fill="(#[0-9a-f]{6})">\s*<rect[^>]*width="6" height="5"/.exec(text)?.[1];
    expect(holeFill(splash)).toBe(holeFill(icon));
    const fill = holeFill(icon) ?? "";
    expect(holes(splash, fill).sort()).toEqual(holes(icon, fill).sort());
    expect(holes(icon, fill)).toHaveLength(10);
  });
});
