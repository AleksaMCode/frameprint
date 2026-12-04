// The main window, mounted in Chromium with a fake backend: opening and
// dropping videos, the quick-then-full renders, settings, cancelling and
// saving, as a user would do them.

import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { page, userEvent } from "vitest/browser";
import { cleanup, render } from "vitest-browser-svelte";
import App from "./App.svelte";
import { FakeBackend } from "./test/backend";

let backend: FakeBackend;

beforeEach(async () => {
  await page.viewport(1200, 780);
  backend = new FakeBackend();
  backend.install();
});

// Unmount first, and let the window finish removing its event listeners
// (which happens a moment later, through the mocks) before removing them.
afterEach(async () => {
  cleanup();
  await new Promise((resolve) => setTimeout(resolve, 0));
  backend.uninstall();
});

/** Lets the window's 250 ms pause before rendering pass, and a bit more. */
function settle(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 400));
}

/** Mounts the window and opens a video with the open dialog. */
async function openFilm(): Promise<void> {
  await render(App);
  await page.getByRole("button", { name: "Open video…" }).click();
  await expect.poll(() => backend.renders.length).toBe(1);
}

/** Opens the Advanced section, where the stripe count, start, end and quick preview are. */
async function openAdvanced(): Promise<void> {
  await page.getByText("Advanced", { exact: true }).click();
  await expect.element(page.getByRole("spinbutton", { name: "Stripes" })).toBeVisible();
}

function canvas(): HTMLCanvasElement {
  const element = document.querySelector("canvas");
  if (element === null) {
    throw new Error("no canvas");
  }
  return element;
}

/** The colour of the preview's pixel at fractions of its width and height. */
function pixelAt(across: number, down = 0.5): number[] {
  const element = canvas();
  const context = element.getContext("2d");
  const x = Math.min(element.width - 1, Math.floor(element.width * across));
  const y = Math.min(element.height - 1, Math.floor(element.height * down));
  const data = context?.getImageData(x, y, 1, 1).data;
  return [...(data ?? [])];
}

/** Moves a range slider to `value`, as dragging it would. */
function slide(element: Element, value: number): void {
  const slider = element as HTMLInputElement;
  slider.value = String(value);
  slider.dispatchEvent(new Event("input", { bubbles: true }));
}

const SAVE_BUTTONS = ["PNG", "SVG", "JSON"];

describe("the main window", () => {
  it("starts empty, with nothing to save", async () => {
    await render(App);
    await expect.element(page.getByText("Open or drop a video to see its barcode.")).toBeVisible();
    for (const name of SAVE_BUTTONS) {
      await expect.element(page.getByRole("button", { name })).toBeDisabled();
    }
    await expect.poll(() => backend.sent("ffmpeg_path").length).toBe(1);
    await expect.element(page.getByText(/FFmpeg was not found/)).not.toBeInTheDocument();
    expect(backend.renders).toHaveLength(0);
  });

  it("warns when FFmpeg is missing", async () => {
    backend.ffmpeg = { missing: "ffmpeg not found next to the program or on PATH" };
    await render(App);
    await expect
      .element(
        page.getByText(
          "FFmpeg was not found, so videos can't be read: ffmpeg not found next to the program or on PATH",
        ),
      )
      .toBeVisible();
  });

  it("shows a quick preview, then replaces it with the full render", async () => {
    await openFilm();
    expect(backend.sent("plugin:dialog|open")).toHaveLength(1);
    await expect.element(page.getByText("film.mkv")).toBeVisible();

    const quick = backend.latest;
    expect(quick.request).toEqual({
      input: "C:\\films\\film.mkv",
      mode: "quick",
      stripes: 1920,
      method: "average",
      k: 5,
      vibrance: 1,
      crop: "auto",
      start: "",
      end: "",
    });
    await expect.element(page.getByText("Reading the video…")).toBeVisible();
    quick.progress(5, 10);
    await expect.element(page.getByText("Quick preview: 50%")).toBeVisible();
    await expect.element(page.getByRole("progressbar")).toHaveAttribute("value", "50");

    quick.finish(["#ff0000", "#0000ff"]);
    await expect
      .element(page.getByText(/^Quick preview\s+·\s+2 stripes\s+·\s+0:02\s+·\s+no crop$/))
      .toBeVisible();
    await expect.element(page.getByLabelText("Barcode preview")).toBeVisible();
    for (const name of SAVE_BUTTONS) {
      await expect.element(page.getByRole("button", { name })).toBeEnabled();
    }
    // The strip is drawn by column: red on the left, blue on the right.
    expect(pixelAt(0)).toEqual([255, 0, 0, 255]);
    expect(pixelAt(0.99)).toEqual([0, 0, 255, 255]);

    // The full render starts by itself.
    await expect.poll(() => backend.renders.length).toBe(2);
    const full = backend.latest;
    expect(full.request).toEqual({ ...quick.request, mode: "full" });
    await expect.element(page.getByText("Full render: starting…")).toBeVisible();
    full.finish(["#00ff00", "#00ff00"], { crop: "1920:800:0:140" });
    await expect
      .element(page.getByText(/^Full render\s+·\s+2 stripes\s+·\s+0:02\s+·\s+crop 1920:800:0:140$/))
      .toBeVisible();
    expect(pixelAt(0)).toEqual([0, 255, 0, 255]);
    // Finished: no progress, nothing more to render.
    await expect.element(page.getByRole("button", { name: "Cancel" })).not.toBeInTheDocument();
    await settle();
    expect(backend.renders).toHaveLength(2);
  });

  it("does nothing when the open dialog is cancelled", async () => {
    backend.openPath = null;
    await render(App);
    await page.getByRole("button", { name: "Open video…" }).click();
    await settle();
    expect(backend.renders).toHaveLength(0);
    await expect.element(page.getByText("Open or drop a video to see its barcode.")).toBeVisible();
  });

  it("highlights the window while a file is dragged over it, and renders a dropped one", async () => {
    await render(App);
    const main = page.getByRole("main");
    // Let the window start listening for drag-and-drop events.
    await settle();

    await backend.dragOver();
    await expect.element(main).toHaveClass("dragging");
    await backend.dragLeave();
    await expect.element(main).not.toHaveClass("dragging");

    await backend.drop("D:\\videos\\other film.mp4");
    await expect.element(main).not.toHaveClass("dragging");
    await expect.element(page.getByText("other film.mp4")).toBeVisible();
    await expect.poll(() => backend.renders.length).toBe(1);
    expect(backend.latest.request.input).toBe("D:\\videos\\other film.mp4");
  });

  it("drops the old video's render as soon as another video is chosen", async () => {
    await openFilm();
    const old = backend.latest;
    await backend.drop("D:/videos/other.mp4");
    await expect.element(page.getByText("other.mp4")).toBeVisible();
    // The old render finishes before the new one starts (within 250 ms).
    old.finish(["#ff0000"]);
    await expect.poll(() => backend.renders.length).toBe(2);
    expect(backend.latest.request).toMatchObject({ input: "D:/videos/other.mp4", mode: "quick" });
    // Its barcode never shows under the new name, and its full render is
    // never asked for.
    await expect.element(page.getByLabelText("Barcode preview")).not.toBeVisible();
    await expect.element(page.getByText(/^Quick preview\s+·/)).not.toBeInTheDocument();
    expect(backend.renders.map((r) => r.request.input)).toEqual([
      "C:\\films\\film.mkv",
      "D:/videos/other.mp4",
    ]);
  });

  it("drops a render with old settings as soon as a setting changes", async () => {
    await openFilm();
    const old = backend.latest;
    await page.getByRole("combobox", { name: "Black bars" }).selectOptions("off");
    // The app stops decoding with the old settings straight away.
    expect(backend.sent("cancel")).toHaveLength(1);
    old.finish(["#ff0000"]);
    await expect.poll(() => backend.renders.length).toBe(2);
    expect(backend.latest.request).toMatchObject({ crop: "off", mode: "quick" });
    await expect.element(page.getByText(/^Quick preview\s+·/)).not.toBeInTheDocument();
  });

  it("skips the quick preview when it is turned off, from the next render on", async () => {
    await render(App);
    await openAdvanced();
    const quick = page.getByRole("checkbox", { name: "Quick preview first" });
    await expect.element(quick).toBeChecked();
    await quick.click();
    await expect.element(quick).not.toBeChecked();

    // Off: a video is rendered in full only, with nothing to save until done.
    await page.getByRole("button", { name: "Open video…" }).click();
    await expect.poll(() => backend.renders.length).toBe(1);
    expect(backend.latest.request.mode).toBe("full");
    for (const name of SAVE_BUTTONS) {
      await expect.element(page.getByRole("button", { name })).toBeDisabled();
    }
    backend.latest.finish(["#0000ff"]);
    await expect.element(page.getByRole("button", { name: "PNG" })).toBeEnabled();
    expect(pixelAt(0.5)).toEqual([0, 0, 255, 255]);
    await settle();
    expect(backend.renders).toHaveLength(1);

    // Changing it starts nothing; it applies to the next render.
    await quick.click();
    await settle();
    expect(backend.renders).toHaveLength(1);
    await page.getByRole("combobox", { name: "Stripe colour" }).selectOptions("dominant");
    await expect.poll(() => backend.renders.length).toBe(2);
    expect(backend.latest.request).toMatchObject({ method: "dominant", mode: "quick" });

    // Turned off during a quick preview, the run going on carries on: no
    // cancel, and the full render follows.
    await quick.click();
    await settle();
    expect(backend.sent("cancel")).toHaveLength(0);
    backend.latest.finish(["#ff0000"]);
    await expect.poll(() => backend.renders.length).toBe(3);
    expect(backend.latest.request.mode).toBe("full");
  });

  it("offers no Cancel while a replacement waits to start", async () => {
    // A pending start has no Cancel of its own: if Cancel were shown during
    // the wait, it would have to stop the pending start too.
    await openFilm();
    backend.latest.progress(3, 10);
    await expect.element(page.getByRole("button", { name: "Cancel" })).toBeVisible();
    await page.getByRole("combobox", { name: "Black bars" }).selectOptions("off");
    await expect.element(page.getByRole("button", { name: "Cancel" })).not.toBeInTheDocument();
    await expect.poll(() => backend.renders.length).toBe(2);
    await expect.element(page.getByRole("button", { name: "Cancel" })).toBeVisible();
  });

  it("renders again when a colour setting changes", async () => {
    await openFilm();
    await expect.element(page.getByLabelText(/Clusters/)).not.toBeInTheDocument();

    await page.getByRole("combobox", { name: "Stripe colour" }).selectOptions("dominant");
    // Named by their labels, so screen readers say what each one sets.
    await expect.element(page.getByRole("slider", { name: "Clusters" })).toBeVisible();
    await expect.element(page.getByRole("slider", { name: "Vibrance" })).toBeVisible();
    await expect.poll(() => backend.renders.length).toBe(2);
    expect(backend.latest.request).toMatchObject({ mode: "quick", method: "dominant" });

    await page.getByRole("combobox", { name: "Black bars" }).selectOptions("off");
    await expect.poll(() => backend.renders.length).toBe(3);
    expect(backend.latest.request).toMatchObject({ mode: "quick", crop: "off" });

    // An answer for a replaced render is dropped.
    backend.renders[0]?.finish(["#ff0000"]);
    await settle();
    await expect.element(page.getByText(/^Quick preview\s+·/)).not.toBeInTheDocument();
  });

  it("only redraws for the layout, hole, turns and size", async () => {
    await openFilm();
    backend.latest.finish(["#ff0000", "#0000ff"]);
    await expect.poll(() => backend.renders.length).toBe(2);
    const shape = (): number => {
      const { width, height } = canvas().getBoundingClientRect();
      return Math.round((width / height) * 100) / 100;
    };
    expect(shape()).toBe(1.78);

    await expect.element(page.getByLabelText(/Hole/)).not.toBeInTheDocument();
    await page.getByRole("combobox", { name: "Shape" }).selectOptions("wheel");
    await expect.element(page.getByLabelText(/Hole/)).toBeVisible();
    await expect.poll(shape).toBe(1);
    // A wheel leaves the corners transparent.
    expect(pixelAt(0, 0)[3]).toBe(0);
    expect(pixelAt(0.5, 0.25)[3]).toBe(255);

    // Rings: square, no hole, the first stripe in the middle and the last
    // outside it.
    await page.getByRole("combobox", { name: "Shape" }).selectOptions("rings");
    await expect.element(page.getByLabelText(/Hole/)).not.toBeInTheDocument();
    expect(shape()).toBe(1);
    await expect.poll(() => pixelAt(0.5, 0.5)).toEqual([255, 0, 0, 255]);
    expect(pixelAt(0.5, 0.1)).toEqual([0, 0, 255, 255]);
    expect(pixelAt(0, 0)[3]).toBe(0);
    // From the edge in: the other way round.
    await page.getByRole("combobox", { name: "Shape" }).selectOptions("rings-in");
    await expect.poll(() => pixelAt(0.5, 0.5)).toEqual([0, 0, 255, 255]);
    expect(pixelAt(0.5, 0.1)).toEqual([255, 0, 0, 255]);
    expect(shape()).toBe(1);

    // Squares fill the size's shape: red in the middle frame, which is as
    // wide as the canvas is, blue around it, nothing transparent.
    await page.getByRole("combobox", { name: "Shape" }).selectOptions("squares");
    await expect.poll(shape).toBe(1.78);
    await expect.poll(() => pixelAt(0.5, 0.5)).toEqual([255, 0, 0, 255]);
    expect(pixelAt(0.3, 0.5)).toEqual([255, 0, 0, 255]);
    expect(pixelAt(0.5, 0.1)).toEqual([0, 0, 255, 255]);
    expect(pixelAt(0.1, 0.5)).toEqual([0, 0, 255, 255]);
    expect(pixelAt(0, 0)).toEqual([0, 0, 255, 255]);
    await expect.element(page.getByLabelText(/Hole/)).not.toBeInTheDocument();
    // From the edge in: the other way round.
    await page.getByRole("combobox", { name: "Shape" }).selectOptions("squares-in");
    await expect.poll(() => pixelAt(0.5, 0.5)).toEqual([0, 0, 255, 255]);
    expect(pixelAt(0, 0)).toEqual([255, 0, 0, 255]);

    // A vertical strip turns the size upright, in the preview and the Size
    // menu: red on top, blue below.
    await page.getByRole("combobox", { name: "Shape" }).selectOptions("strip-vertical");
    await expect.poll(shape).toBe(0.56);
    expect(pixelAt(0.5, 0.25)).toEqual([255, 0, 0, 255]);
    expect(pixelAt(0.5, 0.75)).toEqual([0, 0, 255, 255]);
    expect(pixelAt(0, 0.75)).toEqual([0, 0, 255, 255]);
    const size = page.getByRole("combobox", { name: "Size" }).element() as HTMLSelectElement;
    expect(size.options[0]?.text).toBe("HD · 1080 × 1920");
    await page.getByRole("combobox", { name: "Size" }).selectOptions("1080x1080");
    await expect.poll(shape).toBe(1);
    await page.getByRole("combobox", { name: "Size" }).selectOptions("hd");

    // A skyline takes the size's shape: red, the lighter, is full height;
    // blue, the darker, a sliver on the bottom edge. A waveform centres them.
    await page.getByRole("combobox", { name: "Shape" }).selectOptions("skyline");
    await expect.poll(() => pixelAt(0.75, 0.5)[3]).toBe(0);
    expect(shape()).toBe(1.78);
    expect(pixelAt(0.25, 0.02)).toEqual([255, 0, 0, 255]);
    expect(pixelAt(0.75, 0.995)).toEqual([0, 0, 255, 255]);
    await page.getByRole("combobox", { name: "Shape" }).selectOptions("waveform");
    await expect.poll(() => pixelAt(0.75, 0.5)).toEqual([0, 0, 255, 255]);
    expect(pixelAt(0.75, 0.995)[3]).toBe(0);
    expect(pixelAt(0.25, 0.995)).toEqual([255, 0, 0, 255]);

    // A sunburst is square, with the hole slider: red (the lighter, right
    // half) reaches the rim; blue only just past the hole (20%).
    await page.getByRole("combobox", { name: "Shape" }).selectOptions("sunburst");
    await expect.element(page.getByLabelText(/Hole/)).toBeVisible();
    await expect.poll(shape).toBe(1);
    await expect.poll(() => pixelAt(0.97, 0.5)).toEqual([255, 0, 0, 255]);
    expect(pixelAt(0.03, 0.5)[3]).toBe(0);
    expect(pixelAt(0.5, 0.5)[3]).toBe(0);
    expect(pixelAt(0.39, 0.5)).toEqual([0, 0, 255, 255]);
    // No hole: blue starts at the middle.
    slide(page.getByRole("slider", { name: "Hole" }).element(), 0);
    await expect.poll(() => pixelAt(0.49, 0.5)).toEqual([0, 0, 255, 255]);
    expect(pixelAt(0.39, 0.5)[3]).toBe(0);

    // A spiral of 5 turns (pitch a twelfth of the side): straight down, the
    // first coil is red and the last blue; straight up past its end, clear.
    await page.getByRole("combobox", { name: "Shape" }).selectOptions("spiral");
    await expect.poll(() => pixelAt(0.5, 0.583)).toEqual([255, 0, 0, 255]);
    expect(pixelAt(0.5, 0.917)).toEqual([0, 0, 255, 255]);
    expect(pixelAt(0.5, 0.05)[3]).toBe(0);
    expect(shape()).toBe(1);
    // One turn: the band's first half reaches straight down; the second
    // half is blue.
    slide(page.getByRole("slider", { name: "Turns" }).element(), 1);
    await expect.poll(() => pixelAt(0.75, 0.5)).toEqual([255, 0, 0, 255]);
    expect(pixelAt(0.25, 0.5)).toEqual([0, 0, 255, 255]);

    await page.getByRole("combobox", { name: "Shape" }).selectOptions("strip");
    await page.getByRole("combobox", { name: "Size" }).selectOptions("a3");
    await expect.poll(shape).toBe(1.41);

    await settle();
    expect(backend.renders).toHaveLength(2);
  });

  it("draws a grid in rows of the chosen length, in the size's shape", async () => {
    await openFilm();
    // A 10-minute film, red then blue.
    backend.latest.finish(["#ff0000", "#0000ff"], { durationMs: 600_000 });
    await page.getByRole("combobox", { name: "Shape" }).selectOptions("grid");
    const shape = (): number => {
      const { width, height } = canvas().getBoundingClientRect();
      return Math.round((width / height) * 100) / 100;
    };
    await expect.poll(shape).toBe(1.78);
    // 5-minute rows: red fills the top row, blue the bottom one, with a
    // clear gap between them.
    await expect.poll(() => pixelAt(0.5, 0.2)).toEqual([255, 0, 0, 255]);
    expect(pixelAt(0.5, 0.8)).toEqual([0, 0, 255, 255]);
    expect(pixelAt(0.5, 0.5)[3]).toBe(0);
    // 15-minute rows: one row, two thirds filled, red then blue.
    await page.getByRole("combobox", { name: "Row length" }).selectOptions("900");
    await expect.poll(() => pixelAt(0.2, 0.5)).toEqual([255, 0, 0, 255]);
    expect(pixelAt(0.5, 0.5)).toEqual([0, 0, 255, 255]);
    expect(pixelAt(0.9, 0.5)[3]).toBe(0);
    // Saving sends the row length.
    await page.getByRole("button", { name: "PNG" }).click();
    await expect.poll(() => backend.sent("save").length).toBe(1);
    expect(backend.sent("save")[0]).toMatchObject({
      request: { layout: "grid", rowSeconds: 900 },
    });
    // Only redrawn, never rendered again.
    expect(backend.renders).toHaveLength(2);
  });

  it("keeps the stripe count, start, end and quick preview in a section collapsed at first", async () => {
    await openFilm();
    const advanced = page.getByText("Advanced", { exact: true });
    // Closed, its fields are hidden (and so not found by their roles).
    const fields = [...document.querySelectorAll(".advanced input")];
    expect(fields).toHaveLength(4);
    for (const field of fields) {
      await expect.element(page.elementLocator(field)).not.toBeVisible();
    }
    await openAdvanced();
    for (const field of fields) {
      await expect.element(page.elementLocator(field)).toBeVisible();
    }
    // An invalid value stops renders, so the heading shows it even when closed.
    const stripes = page.getByRole("spinbutton", { name: "Stripes" });
    await stripes.fill("0");
    const field = stripes.element();
    await advanced.click();
    await expect.element(page.elementLocator(field)).not.toBeVisible();
    await expect.element(advanced).toHaveClass("invalid");
    await advanced.click();
    await stripes.fill("8");
    await expect.element(advanced).not.toHaveClass("invalid");
  });

  it("makes every menu, field and slider as wide as the sidebar, whatever is chosen", async () => {
    await openFilm();
    await openAdvanced();
    await page.getByRole("combobox", { name: "Stripe colour" }).selectOptions("dominant");
    const sidebar = page.getByRole("complementary").element();
    const shape = page.getByRole("combobox", { name: "Shape" });
    const open = page.getByRole("button", { name: "Open video…" }).element();
    for (const option of [...(shape.element() as HTMLSelectElement).options]) {
      await shape.selectOptions(option.value);
      // Never sideways: the longest option fits.
      expect(sidebar.scrollWidth, option.value).toBe(sidebar.clientWidth);
      const widths = [...sidebar.querySelectorAll("select, input:not([type='checkbox'])")].map(
        (control) => control.getBoundingClientRect().width,
      );
      expect(new Set(widths), option.value).toEqual(new Set([open.getBoundingClientRect().width]));
    }
  });

  it("keeps the controls in place when the sidebar starts to scroll", async () => {
    await page.viewport(1200, 700);
    await openFilm();
    const sidebar = page.getByRole("complementary").element();
    const colour = page.getByRole("combobox", { name: "Stripe colour" }).element();
    const before = colour.getBoundingClientRect();
    expect(sidebar.scrollHeight).toBeLessThanOrEqual(sidebar.clientHeight);
    // Room for the scrollbar is kept inside the padding, as wide as the
    // padding on the left.
    expect(colour.getBoundingClientRect().left - sidebar.getBoundingClientRect().left).toBe(16);
    expect(sidebar.getBoundingClientRect().width - 1 - sidebar.clientWidth).toBe(8);
    await openAdvanced();
    expect(sidebar.scrollHeight).toBeGreaterThan(sidebar.clientHeight);
    const after = colour.getBoundingClientRect();
    expect([after.left, after.width]).toEqual([before.left, before.width]);
  });

  it("flags an invalid stripe count and does not render it", async () => {
    await openFilm();
    await openAdvanced();
    const stripes = page.getByRole("spinbutton", { name: "Stripes" });
    await stripes.fill("0");
    await expect.element(stripes).toHaveClass("invalid");
    await settle();
    expect(backend.renders).toHaveLength(1);

    await stripes.fill("8");
    await expect.element(stripes).not.toHaveClass("invalid");
    await expect.poll(() => backend.renders.length).toBe(2);
    expect(backend.latest.request.stripes).toBe(8);
  });

  it("renders only part of the film, and says which part", async () => {
    await openFilm();
    await openAdvanced();
    const start = page.getByRole("textbox", { name: "Start" });
    const end = page.getByRole("textbox", { name: "End" });
    await expect.element(start).toHaveValue("");
    await expect.element(end).toHaveAttribute("placeholder", "the end");
    // Not a time: flagged, and not rendered.
    await end.fill("soon");
    await expect.element(end).toHaveClass("invalid");
    await settle();
    expect(backend.renders).toHaveLength(1);
    // Times from the start and before the end.
    await start.fill(" 0:12 ");
    await end.fill("-5s");
    await expect.element(end).not.toHaveClass("invalid");
    await expect.poll(() => backend.renders.length).toBe(2);
    expect(backend.latest.request).toMatchObject({ start: "0:12", end: "-5s", mode: "quick" });
    backend.latest.finish(["#ff0000", "#0000ff"], {
      durationMs: 8_867_000,
      trim: [12_000, 8_879_000],
    });
    await expect
      .element(page.getByText(/^Quick preview\s+·\s+2 stripes\s+·\s+0:12 to 2:27:59\s+·/))
      .toBeVisible();
    // Clearing them uses the whole film again.
    await start.fill("");
    await end.fill("");
    await expect.poll(() => backend.latest.request.end).toBe("");
    expect(backend.latest.request.start).toBe("");
  });

  it("draws the Start and End fields like the other settings", async () => {
    await openFilm();
    await openAdvanced();
    const look = (element: Element): string[] => {
      const style = getComputedStyle(element);
      return [
        style.height,
        style.padding,
        style.border,
        style.borderRadius,
        style.backgroundColor,
        style.color,
        style.font,
      ];
    };
    const stripes = look(page.getByRole("spinbutton", { name: "Stripes" }).element());
    expect(look(page.getByRole("combobox", { name: "Stripe colour" }).element())).toEqual(stripes);
    for (const name of ["Start", "End"]) {
      expect(look(page.getByRole("textbox", { name }).element())).toEqual(stripes);
    }
  });

  it("cancels a render", async () => {
    await openFilm();
    backend.latest.progress(1, 10);
    await page.getByRole("button", { name: "Cancel" }).click();
    expect(backend.sent("cancel")).toHaveLength(1);
    await expect.element(page.getByRole("progressbar")).not.toBeInTheDocument();
    // The backend then reports the cancel; that is not an error.
    backend.latest.cancelled();
    await settle();
    expect(document.querySelector(".preview .error")).toBeNull();
    expect(backend.renders).toHaveLength(1);
  });

  it("says a render was cancelled, and renders it again on request", async () => {
    await render(App);
    await page.getByRole("button", { name: "Open video…" }).click();
    // While a render starts, the pane shows no "Waiting…" of its own.
    expect(document.querySelector(".empty")?.textContent.trim()).toBe("");
    await expect.poll(() => backend.renders.length).toBe(1);
    await page.getByRole("button", { name: "Cancel" }).click();
    backend.latest.cancelled();
    await expect.element(page.getByText("Rendering cancelled.")).toBeVisible();
    await expect
      .element(page.getByText("Changing a colour setting starts it again too."))
      .toBeVisible();
    await expect.element(page.getByText("Waiting…")).not.toBeInTheDocument();

    await page.getByRole("button", { name: "Render again" }).click();
    await expect.poll(() => backend.renders.length).toBe(2);
    expect(backend.latest.request).toMatchObject({ input: "C:\\films\\film.mkv", mode: "quick" });
    await expect.element(page.getByText("Rendering cancelled.")).not.toBeInTheDocument();

    // A colour setting starts it again too, and clears the message.
    await page.getByRole("button", { name: "Cancel" }).click();
    backend.latest.cancelled();
    await expect.element(page.getByText("Rendering cancelled.")).toBeVisible();
    await page.getByRole("combobox", { name: "Black bars" }).selectOptions("off");
    await expect.poll(() => backend.renders.length).toBe(3);
    await expect.element(page.getByText("Rendering cancelled.")).not.toBeInTheDocument();
  });

  it("says what is shown when the full render is cancelled after the preview", async () => {
    await openFilm();
    backend.latest.finish(["#ff0000"]);
    await expect.poll(() => backend.renders.length).toBe(2);
    await page.getByRole("button", { name: "Cancel" }).click();
    backend.latest.cancelled();
    await expect
      .element(page.getByText("Rendering cancelled · showing the quick preview"))
      .toBeVisible();
    expect(pixelAt(0.5)).toEqual([255, 0, 0, 255]);
    await page.getByRole("button", { name: "Render again" }).click();
    await expect.poll(() => backend.renders.length).toBe(3);
    await expect.element(page.getByText(/^Rendering cancelled/)).not.toBeInTheDocument();

    // Cancelled after a setting changed, the barcode from before stays.
    backend.latest.finish(["#ff0000"]);
    await expect.poll(() => backend.renders.length).toBe(4);
    backend.latest.finish(["#ff0000"]);
    await page.getByRole("combobox", { name: "Black bars" }).selectOptions("off");
    await expect.poll(() => backend.renders.length).toBe(5);
    await page.getByRole("button", { name: "Cancel" }).click();
    backend.latest.cancelled();
    await expect
      .element(page.getByText("Rendering cancelled · showing the barcode from before"))
      .toBeVisible();
  });

  it("says a render was cancelled after the preview was saved, or failed to save", async () => {
    await openFilm();
    backend.latest.finish(["#ff0000"]);
    await expect.poll(() => backend.renders.length).toBe(2);
    await page.getByRole("button", { name: "PNG" }).click();
    const saved = page.getByText(
      "Saved film.png (from the quick preview; the full render isn't finished)",
    );
    await expect.element(saved).toBeVisible();

    await page.getByRole("button", { name: "Cancel" }).click();
    backend.latest.cancelled();
    await expect
      .element(page.getByText("Rendering cancelled · showing the quick preview"))
      .toBeVisible();
    await expect.element(saved).toBeVisible();
    await page.getByRole("button", { name: "Render again" }).click();
    await expect.poll(() => backend.renders.length).toBe(3);
    await expect.element(page.getByText(/^Rendering cancelled/)).not.toBeInTheDocument();

    // A save that failed stays said, next to the cancel.
    backend.saveError = "could not write C:\\films\\film.png: access denied";
    await page.getByRole("button", { name: "PNG" }).click();
    const failed = page.getByText("could not write C:\\films\\film.png: access denied");
    await expect.element(failed).toBeVisible();
    await page.getByRole("button", { name: "Cancel" }).click();
    backend.latest.cancelled();
    await expect
      .element(page.getByText("Rendering cancelled · showing the quick preview"))
      .toBeVisible();
    await expect.element(failed).toBeVisible();
  });

  it("numbers each render before sending it", async () => {
    await openFilm();
    expect(backend.calls.map((call) => call.cmd).filter((cmd) => cmd.includes("render"))).toEqual([
      "begin_render",
      "render",
    ]);
    expect(backend.sent("render")[0]?.job).toBe(1);
    backend.latest.finish(["#ff0000"]);
    await expect.poll(() => backend.renders.length).toBe(2);
    expect(backend.sent("render")[1]?.job).toBe(2);
  });

  it("never sends a render that was cancelled while it was being numbered", async () => {
    let answer = (): void => undefined;
    backend.beginGate = new Promise((resolve) => {
      answer = resolve;
    });
    await render(App);
    await page.getByRole("button", { name: "Open video…" }).click();
    await expect.poll(() => backend.sent("begin_render").length).toBe(1);
    await page.getByRole("button", { name: "Cancel" }).click();
    answer();
    await settle();
    expect(backend.sent("render")).toHaveLength(0);
    expect(backend.sent("cancel")).toHaveLength(1);
    await expect.element(page.getByRole("progressbar")).not.toBeInTheDocument();
    expect(document.querySelector(".preview .error")).toBeNull();
  });

  it("renders a cancelled video again when it is reopened", async () => {
    await openFilm();
    await page.getByRole("button", { name: "Cancel" }).click();
    backend.latest.cancelled();
    await settle();

    await page.getByRole("button", { name: "Open video…" }).click();
    await expect.poll(() => backend.renders.length).toBe(2);
    expect(backend.latest.request).toMatchObject({ input: "C:\\films\\film.mkv", mode: "quick" });

    // Dropping it works the same way.
    await page.getByRole("button", { name: "Cancel" }).click();
    backend.latest.cancelled();
    await backend.drop("C:\\films\\film.mkv");
    await expect.poll(() => backend.renders.length).toBe(3);
  });

  it("tries a failed video again when it is reopened", async () => {
    await openFilm();
    backend.latest.fail("ffprobe failed");
    await expect.element(page.getByText("ffprobe failed")).toBeVisible();

    await page.getByRole("button", { name: "Open video…" }).click();
    await expect.poll(() => backend.renders.length).toBe(2);
    await expect.element(page.getByText("ffprobe failed")).not.toBeInTheDocument();
  });

  it("keeps a running render when its video is reopened", async () => {
    await openFilm();
    const running = backend.latest;
    await page.getByRole("button", { name: "Open video…" }).click();
    await settle();
    expect(backend.renders).toHaveLength(1);
    expect(backend.sent("cancel")).toHaveLength(0);
    running.finish(["#ff0000"]);
    await expect.element(page.getByText(/^Quick preview\s+·/)).toBeVisible();
  });

  it("says why a render failed", async () => {
    await openFilm();
    backend.latest.fail("could not read film.mkv: ffprobe failed");
    await expect.element(page.getByText("could not read film.mkv: ffprobe failed")).toBeVisible();
    await expect.element(page.getByRole("progressbar")).not.toBeInTheDocument();
  });

  it("offers the log next to a failure, and says when it cannot be shown", async () => {
    await openFilm();
    backend.latest.fail("ffprobe failed");
    await page.getByRole("button", { name: "Show log" }).click();
    expect(backend.sent("show_log")).toHaveLength(1);

    backend.showLogError = "no file manager";
    await page.getByRole("button", { name: "Show log" }).click();
    await expect
      .element(page.getByText("ffprobe failed (the log could not be shown: no file manager)"))
      .toBeVisible();
  });

  it("saves with the chosen layout, hole, turns and size", async () => {
    await openFilm();
    backend.latest.finish(["#ff0000", "#0000ff"]);
    await page.getByRole("combobox", { name: "Shape" }).selectOptions("wheel");
    await page.getByRole("combobox", { name: "Size" }).selectOptions("1080x1080");

    await page.getByRole("button", { name: "PNG" }).click();
    await expect
      .element(
        page.getByText("Saved film.png (from the quick preview; the full render isn't finished)"),
      )
      .toBeVisible();
    expect(backend.sent("plugin:dialog|save")).toEqual([
      expect.objectContaining({
        options: { defaultPath: "film.png", filters: [{ name: "PNG image", extensions: ["png"] }] },
      }),
    ]);
    expect(backend.sent("save")).toEqual([
      {
        request: {
          path: "C:\\films\\film.png",
          layout: "wheel",
          hole: 20,
          equalArea: false,
          turns: 5,
          rowSeconds: 300,
          size: "1080x1080",
        },
      },
    ]);

    // After the full render, the note about the preview goes away.
    await expect.poll(() => backend.renders.length).toBe(2);
    backend.latest.finish(["#ff0000", "#0000ff"]);
    backend.savePath = "C:\\out\\barcode.svg";
    await page.getByRole("combobox", { name: "Shape" }).selectOptions("spiral");
    slide(page.getByRole("slider", { name: "Turns" }).element(), 8);
    await page.getByRole("button", { name: "SVG" }).click();
    await expect.element(page.getByText("Saved barcode.svg", { exact: true })).toBeVisible();
    expect(backend.sent("save").at(-1)).toEqual({
      request: {
        path: "C:\\out\\barcode.svg",
        layout: "spiral",
        hole: 20,
        equalArea: false,
        turns: 8,
        rowSeconds: 300,
        size: "1080x1080",
      },
    });
  });

  it("draws and saves rings of equal area on request, without rendering again", async () => {
    await openFilm();
    backend.latest.finish(["#ff0000", "#0000ff"]);
    await expect.poll(() => backend.renders.length).toBe(2);
    const ringWidth = page.getByRole("combobox", { name: "Ring width" });
    await expect.element(ringWidth).not.toBeInTheDocument();
    await page.getByRole("combobox", { name: "Shape" }).selectOptions("rings");
    await expect.element(ringWidth).toHaveValue("equal");

    // 0.6 of the radius out: past the middle of equal widths (blue), but
    // inside red's disc of half the area, which reaches √½ ≈ 0.71.
    await expect.poll(() => pixelAt(0.5, 0.2)).toEqual([0, 0, 255, 255]);
    await ringWidth.selectOptions("area");
    await expect.poll(() => pixelAt(0.5, 0.2)).toEqual([255, 0, 0, 255]);
    expect(pixelAt(0.5, 0.05)).toEqual([0, 0, 255, 255]);
    // Inward too: blue, the last stripe, is the middle disc.
    await page.getByRole("combobox", { name: "Shape" }).selectOptions("rings-in");
    await expect.element(ringWidth).toHaveValue("area");
    await expect.poll(() => pixelAt(0.5, 0.2)).toEqual([0, 0, 255, 255]);
    await settle();
    expect(backend.renders).toHaveLength(2);

    await page.getByRole("button", { name: "PNG" }).click();
    await expect.element(page.getByText(/^Saved film\.png/)).toBeVisible();
    expect(backend.sent("save").at(-1)).toMatchObject({
      request: { layout: "rings-in", equalArea: true },
    });
    // Other layouts have no ring size.
    await page.getByRole("combobox", { name: "Shape" }).selectOptions("wheel");
    await expect.element(ringWidth).not.toBeInTheDocument();
  });

  it("takes a custom size, used exactly as typed, and refuses one too large", async () => {
    await openFilm();
    backend.latest.finish(["#ff0000", "#0000ff"]);
    await expect.poll(() => backend.renders.length).toBe(2);
    const shape = (): number => {
      const { width, height } = canvas().getBoundingClientRect();
      return Math.round((width / height) * 100) / 100;
    };
    const sizeMenu = page.getByRole("combobox", { name: "Size" });
    const width = page.getByRole("spinbutton", { name: "Width" });
    const height = page.getByRole("spinbutton", { name: "Height" });
    await expect.element(width).not.toBeInTheDocument();

    // Custom… starts from the size it replaces, as it was shown: upright for
    // a vertical strip.
    await page.getByRole("combobox", { name: "Shape" }).selectOptions("strip-vertical");
    await sizeMenu.selectOptions("custom");
    await expect.element(width).toHaveValue(1080);
    await expect.element(height).toHaveValue(1920);
    await expect.poll(shape).toBe(0.56);
    // The fields are as wide as the other controls.
    const open = page.getByRole("button", { name: "Open video…" }).element();
    for (const field of [width, height]) {
      expect(field.element().getBoundingClientRect().width).toBe(
        open.getBoundingClientRect().width,
      );
    }

    // Typed sizes are kept as they are, even landscape for a vertical strip,
    // and only redraw.
    await width.fill("1920");
    await height.fill("1080");
    await expect.poll(shape).toBe(1.78);
    await settle();
    expect(backend.renders).toHaveLength(2);

    // A bad side is marked on its own and stops saving.
    await height.fill("0");
    await expect.element(height).toHaveClass("invalid");
    await expect.element(width).not.toHaveClass("invalid");
    for (const name of SAVE_BUTTONS) {
      await expect.element(page.getByRole("button", { name })).toBeDisabled();
    }
    await expect.element(page.getByText("at most 100 million pixels")).not.toBeInTheDocument();
    // Too many pixels together marks both, and says why.
    await width.fill("20000");
    await height.fill("6000");
    await expect.element(width).toHaveClass("invalid");
    await expect.element(height).toHaveClass("invalid");
    await expect.element(page.getByText("at most 100 million pixels")).toBeVisible();
    await expect.element(page.getByRole("button", { name: "PNG" })).toBeDisabled();

    await width.fill("1200");
    await height.fill("300");
    await expect.element(page.getByText("at most 100 million pixels")).not.toBeInTheDocument();
    await expect.poll(shape).toBe(4);
    await page.getByRole("button", { name: "PNG" }).click();
    await expect.element(page.getByText(/^Saved film\.png/)).toBeVisible();
    expect(backend.sent("save").at(-1)).toMatchObject({
      request: { layout: "strip-vertical", size: "1200x300" },
    });

    // Back to a preset: the fields go, and the preset turns upright again.
    await sizeMenu.selectOptions("hd");
    await expect.element(width).not.toBeInTheDocument();
    await expect.poll(shape).toBe(0.56);
    // Choosing Custom… again fills it from that preset.
    await page.getByRole("combobox", { name: "Shape" }).selectOptions("strip");
    await sizeMenu.selectOptions("a3");
    await sizeMenu.selectOptions("custom");
    await expect.element(width).toHaveValue(4961);
    await expect.element(height).toHaveValue(3508);
  });

  it("reports a save correctly when another video is chosen while it is saving", async () => {
    await openFilm();
    backend.latest.finish(["#ff0000", "#0000ff"]);
    let saved = (): void => undefined;
    backend.saveGate = new Promise((resolve) => {
      saved = resolve;
    });
    await page.getByRole("button", { name: "PNG" }).click();
    await expect.element(page.getByText("Saving…")).toBeVisible();

    await backend.drop("D:/videos/other.mp4");
    await expect.element(page.getByText("other.mp4")).toBeVisible();
    // A large print size takes a while: the new video's render has started.
    await expect.poll(() => backend.renders.length).toBe(2);
    saved();
    await expect
      .element(
        page.getByText("Saved film.png (from the quick preview; the full render isn't finished)"),
      )
      .toBeVisible();
    expect(document.querySelector(".preview .error")).toBeNull();
  });

  it("describes what was saved, even when a newer render shows by then", async () => {
    await openFilm();
    backend.latest.finish(["#ff0000"]);
    await expect.poll(() => backend.renders.length).toBe(2);
    let saved = (): void => undefined;
    backend.saveGate = new Promise((resolve) => {
      saved = resolve;
    });
    // The quick preview is being saved when the full render finishes.
    await page.getByRole("button", { name: "PNG" }).click();
    await expect.poll(() => backend.sent("save").length).toBe(1);
    backend.latest.finish(["#00ff00"]);
    await expect.element(page.getByText(/^Full render\s+·/)).toBeVisible();
    saved();
    await expect
      .element(
        page.getByText("Saved film.png (from the quick preview; the full render isn't finished)"),
      )
      .toBeVisible();
  });

  it("says why saving failed, and writes nothing when the dialog is cancelled", async () => {
    await openFilm();
    backend.latest.finish(["#ff0000"]);
    backend.saveError = "could not write C:\\films\\film.png: access denied";
    await page.getByRole("button", { name: "PNG" }).click();
    await expect
      .element(page.getByText("could not write C:\\films\\film.png: access denied"))
      .toBeVisible();

    backend.savePath = null;
    await page.getByRole("button", { name: "JSON" }).click();
    await settle();
    expect(backend.sent("save")).toHaveLength(1);
  });

  it("keeps the file name visible when the sidebar overflows", async () => {
    await page.viewport(1000, 500);
    await openFilm();
    await page.getByRole("combobox", { name: "Stripe colour" }).selectOptions("dominant");
    await expect.element(page.getByLabelText(/Vibrance/)).toBeVisible();
    const name = page.getByText("film.mkv").element();
    expect(name.getBoundingClientRect().height).toBeGreaterThan(10);
    // The sidebar scrolls instead.
    const sidebar = page.getByRole("complementary").element();
    expect(sidebar.scrollHeight).toBeGreaterThan(sidebar.clientHeight);
  });

  it("offers the layouts in a menu after the colour settings", async () => {
    await render(App);
    const shape = page.getByRole("combobox", { name: "Shape" });
    await expect.element(shape).toHaveValue("strip");
    const options = [...(shape.element() as HTMLSelectElement).options];
    expect(options.map((option) => [option.value, option.text])).toEqual([
      ["strip", "Strip · side by side"],
      ["strip-vertical", "Strip · top to bottom"],
      ["wheel", "Wheel · around a circle"],
      ["rings", "Rings · from the centre out"],
      ["rings-in", "Rings · from the edge in"],
      ["squares", "Squares · from the centre out"],
      ["squares-in", "Squares · from the edge in"],
      ["spiral", "Spiral · coiled from the centre"],
      ["grid", "Grid · rows read like text"],
      ["skyline", "Skyline · bars as tall as they're light"],
      ["waveform", "Waveform · the skyline mirrored"],
      ["sunburst", "Sunburst · the skyline around a circle"],
    ]);

    // Tab from the colour settings lands on it, then on the closed Advanced
    // section and the Size, skipping the fields inside.
    await page.getByRole("combobox", { name: "Black bars" }).click();
    await userEvent.keyboard("{Escape}{Tab}");
    expect(document.activeElement).toBe(shape.element());
    await userEvent.keyboard("{Tab}");
    expect(document.activeElement).toBe(page.getByText("Advanced", { exact: true }).element());
    await userEvent.keyboard("{Tab}");
    expect(document.activeElement).toBe(page.getByRole("combobox", { name: "Size" }).element());
    // Enter opens it, and Tab then goes through its fields.
    await userEvent.keyboard("{Shift>}{Tab}{/Shift}{Enter}{Tab}");
    expect(document.activeElement).toBe(
      page.getByRole("spinbutton", { name: "Stripes" }).element(),
    );

    // The hole is offered for the wheel only.
    await shape.selectOptions("wheel");
    await expect.element(page.getByLabelText(/Hole/)).toBeVisible();
    await expect.element(page.getByLabelText(/Turns/)).not.toBeInTheDocument();
    await shape.selectOptions("rings");
    await expect.element(page.getByLabelText(/Hole/)).not.toBeInTheDocument();
    // Each slider is named by its label, its value read out separately.
    await expect.element(page.getByRole("slider", { name: "Hole" })).not.toBeInTheDocument();
    await shape.selectOptions("wheel");
    await expect.element(page.getByRole("slider", { name: "Hole" })).toBeVisible();
    await shape.selectOptions("rings");
    // The turns for the spiral only.
    await shape.selectOptions("spiral");
    await expect.element(page.getByRole("slider", { name: "Turns" })).toBeVisible();
    await expect.element(page.getByLabelText(/Hole/)).not.toBeInTheDocument();
    await expect.element(page.getByLabelText("Row length")).not.toBeInTheDocument();
    // The row length for the grid only.
    await shape.selectOptions("grid");
    const rowLength = page.getByRole("combobox", { name: "Row length" });
    await expect.element(rowLength).toHaveValue("300");
    const lengths = [...(rowLength.element() as HTMLSelectElement).options].map((o) => o.text);
    expect(lengths).toEqual(["1 minute", "2 minutes", "5 minutes", "10 minutes", "15 minutes"]);
    await expect.element(page.getByRole("slider", { name: "Turns" })).not.toBeInTheDocument();
  });

  it("opens the About panel from the sidebar", async () => {
    await render(App);
    await page.getByRole("button", { name: "About frameprint" }).click();
    await expect.element(page.getByRole("dialog", { name: "frameprint" })).toBeVisible();
    await page.getByRole("button", { name: "Close" }).click();
    await expect.element(page.getByRole("dialog")).not.toBeInTheDocument();
  });
});
