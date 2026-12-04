// The About panel, mounted on its own in Chromium with a fake backend.

import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { cdp, page, userEvent } from "vitest/browser";
import { cleanup, render } from "vitest-browser-svelte";
import About from "./About.svelte";
import { SHOW_LOADING_AFTER_MS } from "./lib/about";
import { ABOUT, FakeBackend } from "./test/backend";

let backend: FakeBackend;

beforeEach(() => {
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

/** The panel's `<dialog>`. */
function panel(): HTMLDialogElement {
  const dialog = document.querySelector("dialog.about");
  if (!(dialog instanceof HTMLDialogElement)) {
    throw new Error("the About panel is not mounted");
  }
  return dialog;
}

/** Chrome DevTools, typed as far as these tests use it. */
const devTools = cdp as unknown as () => {
  send: (method: string, params: object) => Promise<unknown>;
};

/** Mounts the panel, opened. */
async function openPanel(): Promise<void> {
  await render(About, { open: true });
  await expect.element(page.getByText(/^Version 1\.0\.0/)).toBeVisible();
}

describe("the About panel", () => {
  it("stays closed until asked", async () => {
    await render(About, { open: false });
    await expect.element(page.getByRole("dialog")).not.toBeInTheDocument();
    expect(backend.sent("about")).toHaveLength(0);
  });

  /** Holds the next About answer until the returned function is called. */
  function holdAbout(): () => void {
    let answer = (): void => undefined;
    backend.aboutGates.push(
      new Promise((resolve) => {
        answer = resolve;
      }),
    );
    return answer;
  }

  it("opens once its details are in, at its full size", async () => {
    const answer = holdAbout();
    await render(About, { open: true });
    await new Promise((resolve) => setTimeout(resolve, SHOW_LOADING_AFTER_MS / 3));
    expect(panel().open).toBe(false);
    expect(backend.sent("about")).toHaveLength(1);

    answer();
    await expect.poll(() => panel().open).toBe(true);
    // Shown with the details at once, never with "Loading…".
    expect(panel().textContent).toContain("windows x86_64");
    expect(panel().textContent).not.toContain("Loading…");
  });

  it("opens with Loading… when the details are slow", async () => {
    const answer = holdAbout();
    const started = performance.now();
    await render(About, { open: true });
    await expect.poll(() => panel().open).toBe(true);
    expect(performance.now() - started).toBeGreaterThanOrEqual(SHOW_LOADING_AFTER_MS - 20);
    await expect.element(page.getByText("Loading…")).toBeVisible();

    answer();
    await expect.element(page.getByText("windows x86_64")).toBeVisible();
    await expect.element(page.getByText("Loading…")).not.toBeInTheDocument();
  });

  it("stays closed when closed before it was shown", async () => {
    const answer = holdAbout();
    const about = await render(About, { open: true });
    await about.rerender({ open: false });
    answer();
    await new Promise((resolve) => setTimeout(resolve, SHOW_LOADING_AFTER_MS + 100));
    expect(panel().open).toBe(false);
  });

  /** A transition seen starting on the panel or its backdrop. */
  interface Seen {
    pseudo: string;
    property: string;
    /** Its length in milliseconds, as the styles gave it when it started. */
    duration: number;
  }

  /**
   * Records, inside the page, every transition that starts on the panel or
   * its backdrop from now on, until `stop` is called. The tests wait on the
   * browser automation, which may only answer after a short transition has
   * already ended and left the running ones; recorded here, it is seen
   * whenever the test gets to look.
   */
  function watchTransitions(): { seen: Seen[]; stop: () => void } {
    const seen: Seen[] = [];
    const listener = (event: TransitionEvent): void => {
      const { target } = event;
      if (!(target instanceof HTMLDialogElement) || !target.classList.contains("about")) {
        return;
      }
      // Read from the styles, not the running animation: when the page is
      // busy, a transition may already be over by the time this runs.
      const style = getComputedStyle(target, event.pseudoElement || null);
      const properties = style.transitionProperty.split(",").map((name) => name.trim());
      const durations = style.transitionDuration.split(",").map((time) => time.trim());
      const index = properties.indexOf(event.propertyName);
      const time = durations[index % durations.length] ?? "";
      seen.push({
        pseudo: event.pseudoElement,
        property: event.propertyName,
        duration: Math.round(
          time.endsWith("ms") ? Number.parseFloat(time) : Number.parseFloat(time) * 1000,
        ),
      });
    };
    document.addEventListener("transitionrun", listener);
    return {
      seen,
      stop: () => {
        document.removeEventListener("transitionrun", listener);
      },
    };
  }

  it("fades and grows in when opened, and fades out when closed", async () => {
    const opening = watchTransitions();
    await render(About, { open: true });
    const dialog = panel();
    await expect
      .poll(() => opening.seen)
      .toEqual(
        expect.arrayContaining([
          { pseudo: "", property: "opacity", duration: 180 },
          { pseudo: "", property: "transform", duration: 180 },
          { pseudo: "::backdrop", property: "opacity", duration: 180 },
        ]),
      );
    opening.stop();
    // It ends fully shown, at full size.
    await expect.poll(() => getComputedStyle(dialog).opacity).toBe("1");
    expect(getComputedStyle(dialog).transform).toBe("none");

    // Closing (here with Esc) fades it out, a little faster, and only then
    // hides it.
    const closing = watchTransitions();
    await userEvent.keyboard("{Escape}");
    expect(dialog.open).toBe(false);
    // Hiding is itself a transition of the same length, so it waits for the
    // fade.
    await expect
      .poll(() => closing.seen)
      .toEqual(
        expect.arrayContaining([
          { pseudo: "", property: "opacity", duration: 140 },
          { pseudo: "", property: "display", duration: 140 },
        ]),
      );
    closing.stop();
    await expect.poll(() => getComputedStyle(dialog).display).toBe("none");
  });

  it("opens and closes at once when the system asks for less motion", async () => {
    const session = devTools();
    await session.send("Emulation.setEmulatedMedia", {
      features: [{ name: "prefers-reduced-motion", value: "reduce" }],
    });
    try {
      await render(About, { open: true });
      const dialog = panel();
      expect(dialog.getAnimations()).toEqual([]);
      expect(getComputedStyle(dialog).opacity).toBe("1");
      await userEvent.keyboard("{Escape}");
      expect(getComputedStyle(dialog).display).toBe("none");
    } finally {
      await session.send("Emulation.setEmulatedMedia", { features: [] });
    }
  });

  it("shows the version, commit, author, licence and system", async () => {
    await openPanel();
    const dialog = page.getByRole("dialog", { name: "frameprint" });
    await expect.element(dialog).toBeVisible();
    await expect.element(dialog.getByText("· 72bc3d623c98")).toBeVisible();
    await expect.element(dialog.getByText("Aleksa Majkić", { exact: false })).toBeVisible();
    await expect.element(dialog.getByText("· aleksamcode@gmail.com")).toBeVisible();
    await expect
      .element(dialog.getByRole("definition").nth(1))
      .toMatchTextContent(/^MIT\s+View licence$/);
    await expect.element(dialog.getByText("windows x86_64")).toBeVisible();
    await expect
      .element(dialog.getByRole("button", { name: "github.com/AleksaMCode/frameprint" }))
      .toBeVisible();
  });

  it("shows the licence text on request", async () => {
    await openPanel();
    await expect
      .element(page.getByText("Copyright (c) 2026", { exact: false }))
      .not.toBeInTheDocument();
    await page.getByRole("button", { name: "View licence" }).click();
    await expect
      .element(page.getByText("Copyright (c) 2026 Aleksa Majkić", { exact: false }))
      .toBeVisible();
    await page.getByRole("button", { name: "Hide licence" }).click();
    await expect
      .element(page.getByText("Copyright (c) 2026", { exact: false }))
      .not.toBeInTheDocument();
  });

  it("names the FFmpeg in use and its licence", async () => {
    await openPanel();
    await expect
      .element(page.getByText(/FFmpeg n9\.1-7-gb19b76de55-20261130\s+\(shipped with frameprint\)/))
      .toBeVisible();
    await expect.element(page.getByText(/licensed under the\s+LGPL 3\.0 or later/)).toBeVisible();
    await expect.element(page.getByText("C:\\frameprint\\ffmpeg.exe")).toBeVisible();
  });

  it("says when FFmpeg is installed on the computer rather than shipped", async () => {
    backend.about = {
      ...ABOUT,
      ffmpeg: { Ok: { ...("Ok" in ABOUT.ffmpeg ? ABOUT.ffmpeg.Ok : never()), bundled: false } },
    };
    await openPanel();
    await expect.element(page.getByText(/installed on this computer/)).toBeVisible();
  });

  it("says why FFmpeg is missing, without FFmpeg links", async () => {
    backend.about = { ...ABOUT, ffmpeg: { Err: "ffmpeg not found on PATH" } };
    await openPanel();
    await expect
      .element(page.getByText("FFmpeg was not found: ffmpeg not found on PATH"))
      .toBeVisible();
    await expect
      .element(page.getByRole("button", { name: "FFmpeg source code" }))
      .not.toBeInTheDocument();
  });

  it("opens pages by name only", async () => {
    await openPanel();
    for (const name of [
      "github.com/AleksaMCode/frameprint",
      "FFmpeg source code",
      "FFmpeg licence",
      "Open an issue",
    ]) {
      await page.getByRole("button", { name }).click();
    }
    expect(backend.sent("open_link")).toEqual([
      { link: "repository" },
      { link: "ffmpegSource" },
      { link: "ffmpegLicence" },
      { link: "issues" },
    ]);
  });

  it("says where the log is and shows it in the file manager", async () => {
    await openPanel();
    const log = page.getByRole("definition").filter({ hasText: "frameprint.log" });
    await expect
      .element(log)
      .toMatchTextContent(/^~\\AppData\\Local\\frameprint\\logs\\frameprint\.log\s+Show$/);
    await log.getByRole("button", { name: "Show" }).click();
    expect(backend.sent("show_log")).toHaveLength(1);

    backend.showLogError = "no file manager";
    await log.getByRole("button", { name: "Show" }).click();
    await expect.element(page.getByText("no file manager")).toBeVisible();
  });

  it("shows the folder of licence files in the file manager", async () => {
    await openPanel();
    const licences = page.getByRole("definition").filter({ hasText: "Licences of FFmpeg" });
    await expect
      .element(licences)
      .toMatchTextContent(/^Licences of FFmpeg and the libraries frameprint is built with\s+Show$/);
    await licences.getByRole("button", { name: "Show" }).click();
    expect(backend.sent("show_licences")).toHaveLength(1);

    backend.showLicencesError = "no file manager";
    await licences.getByRole("button", { name: "Show" }).click();
    await expect.element(page.getByText("no file manager")).toBeVisible();
  });

  it("says development builds have no licence files", async () => {
    backend.about = { ...ABOUT, licences: null };
    await openPanel();
    await expect.element(page.getByText("licences are included in installed builds")).toBeVisible();
    await expect.element(page.getByRole("button", { name: "Show", exact: true })).toBeVisible();
  });

  it("says when the system has no folder for the log", async () => {
    backend.about = { ...ABOUT, logFile: null, licences: null };
    await openPanel();
    await expect.element(page.getByText("no folder for it on this system")).toBeVisible();
    await expect
      .element(page.getByRole("button", { name: "Show", exact: true }))
      .not.toBeInTheDocument();
  });

  it("copies the details for a bug report, or says it could not", async () => {
    await openPanel();
    await expect
      .element(page.getByText(/frameprint 1\.0\.0 \(commit 72bc3d623c98\)/))
      .toBeVisible();
    await page.getByRole("button", { name: "Copy details" }).click();
    await expect.element(page.getByRole("status")).toHaveTextContent("Copied.");
    expect(backend.sent("copy_details")).toHaveLength(1);

    backend.copyError = "no clipboard";
    await page.getByRole("button", { name: "Copy details" }).click();
    await expect
      .element(page.getByRole("status"))
      .toMatchTextContent(/^Couldn't copy \(no clipboard\); select the text above instead\.$/);
  });

  it("closes with Close, Escape or a click outside, and reloads when opened again", async () => {
    const panel = await render(About, { open: true });
    const dialog = page.getByRole("dialog");
    await expect.element(dialog).toBeVisible();

    await page.getByRole("button", { name: "Close" }).click();
    await expect.element(dialog).not.toBeInTheDocument();

    await panel.rerender({ open: true });
    await expect.element(dialog).toBeVisible();
    await userEvent.keyboard("{Escape}");
    await expect.element(dialog).not.toBeInTheDocument();

    await panel.rerender({ open: true });
    await expect.element(dialog).toBeVisible();
    // The dialog element itself only receives clicks on its backdrop.
    document.querySelector("dialog")?.click();
    await expect.element(dialog).not.toBeInTheDocument();

    // Every opening asks again: FFmpeg may have changed meanwhile.
    expect(backend.sent("about")).toHaveLength(3);
  });

  it("shows the latest details when an older answer arrives last", async () => {
    let first = (): void => undefined;
    backend.aboutGates.push(
      new Promise((resolve) => {
        first = resolve;
      }),
    );
    const panel = await render(About, { open: true });
    await expect.element(page.getByText("Loading…")).toBeVisible();
    await page.getByRole("button", { name: "Close" }).click();

    // Reopened: FFmpeg has gone missing meanwhile; this answer comes first.
    backend.about = { ...ABOUT, ffmpeg: { Err: "ffmpeg not found on PATH" } };
    await panel.rerender({ open: true });
    await expect
      .element(page.getByText("FFmpeg was not found: ffmpeg not found on PATH"))
      .toBeVisible();

    // The first opening's answer, from before, arrives last and is ignored.
    first();
    await new Promise((resolve) => setTimeout(resolve, 100));
    await expect
      .element(page.getByText("FFmpeg was not found: ffmpeg not found on PATH"))
      .toBeVisible();
    await expect.element(page.getByText(/shipped with frameprint/)).not.toBeInTheDocument();
  });

  it("does not show the last opening's details, or mix them with a new error", async () => {
    const panel = await render(About, { open: true });
    await expect.element(page.getByText("windows x86_64")).toBeVisible();
    await page.getByRole("button", { name: "Close" }).click();

    let answer = (): void => undefined;
    backend.aboutGates.push(
      new Promise((resolve) => {
        answer = resolve;
      }),
    );
    backend.aboutError = "the app is busy";
    await panel.rerender({ open: true });
    await expect.element(page.getByText("Loading…")).toBeVisible();
    await expect.element(page.getByText("windows x86_64")).not.toBeInTheDocument();
    answer();
    await expect.element(page.getByText("the app is busy")).toBeVisible();
    await expect.element(page.getByText("windows x86_64")).not.toBeInTheDocument();
  });

  /** Holds the actions' answers until the returned function is called. */
  function holdActions(): () => void {
    let release = (): void => undefined;
    backend.actionGate = new Promise((resolve) => {
      release = resolve;
    });
    return release;
  }

  for (const [action, fail] of [
    ["a link", () => (backend.openLinkError = "no browser")],
    ["Show log", () => (backend.showLogError = "no browser")],
    ["Show licences", () => (backend.showLicencesError = "no browser")],
  ] as const) {
    it(`ignores ${action} failing after the panel was closed and opened again`, async () => {
      fail();
      const release = holdActions();
      const panel = await render(About, { open: true });
      const button = {
        "a link": page.getByRole("button", { name: "github.com/AleksaMCode/frameprint" }),
        "Show log": page.getByRole("button", { name: "Show", exact: true }).first(),
        "Show licences": page.getByRole("button", { name: "Show", exact: true }).last(),
      }[action];
      await button.click();
      await page.getByRole("button", { name: "Close" }).click();

      // Opened again, and still loading when the old failure arrives.
      let answer = (): void => undefined;
      backend.aboutGates.push(
        new Promise((resolve) => {
          answer = resolve;
        }),
      );
      await panel.rerender({ open: true });
      await expect.element(page.getByText("Loading…")).toBeVisible();
      release();
      await new Promise((resolve) => setTimeout(resolve, 100));
      await expect.element(page.getByText("Loading…")).toBeVisible();
      await expect.element(page.getByText("no browser")).not.toBeInTheDocument();

      answer();
      await expect.element(page.getByText("windows x86_64")).toBeVisible();
      await expect.element(page.getByText("no browser")).not.toBeInTheDocument();
    });
  }

  it("does not say Copied. for a copy from an earlier opening", async () => {
    const release = holdActions();
    const panel = await render(About, { open: true });
    await page.getByRole("button", { name: "Copy details" }).click();
    await page.getByRole("button", { name: "Close" }).click();
    await panel.rerender({ open: true });
    await expect.element(page.getByText("windows x86_64")).toBeVisible();

    release();
    await new Promise((resolve) => setTimeout(resolve, 100));
    await expect.element(page.getByRole("status")).toHaveTextContent("");

    // This opening's own copy is still reported.
    await page.getByRole("button", { name: "Copy details" }).click();
    await expect.element(page.getByRole("status")).toHaveTextContent("Copied.");
  });

  it("lines up every value in the facts list", async () => {
    await openPanel();
    const starts = [...document.querySelectorAll(".about-facts dd")].map((dd) => {
      const range = document.createRange();
      range.selectNodeContents(dd);
      return Math.round(range.getClientRects()[0]?.left ?? -1);
    });
    expect(starts).toHaveLength(6);
    expect(new Set(starts).size).toBe(1);
  });
});

function never(): never {
  throw new Error("unreachable");
}
