// The splash shown on every start: the icon builds itself (splash.css),
// then the splash fades away and leaves the window underneath, which is
// ready by then. It never holds anything up: a click or a key press skips
// it, and it is gone after a few seconds even if no animation ever runs.

/** How long the finished splash stays before fading. */
export const HOLD_MS = 300;
/** How long the finished icon shows when animations are turned down. */
export const STILL_MS = 600;
/** How long fading out takes; matches `.splash`'s transition. */
export const FADE_MS = 250;
/** When the splash goes at the latest, whatever happened. */
export const LATEST_MS = 4000;

/** The animation that finishes last: the name fading in. */
const LAST_ANIMATION = "splash-name-in";

/**
 * Plays `splash` and removes it from the page. Resolves once it is gone.
 *
 * With `reducedMotion` (the system's setting by default) the finished icon
 * shows briefly instead of the animation.
 */
export function playSplash(
  splash: HTMLElement | null,
  reducedMotion: boolean = prefersReducedMotion(),
): Promise<void> {
  if (splash === null) {
    return Promise.resolve();
  }
  return new Promise((resolve) => {
    const timers: number[] = [];
    let leaving = false;

    const leave = (): void => {
      if (leaving) {
        return;
      }
      leaving = true;
      timers.forEach((timer) => {
        clearTimeout(timer);
      });
      splash.removeEventListener("animationend", finished);
      splash.removeEventListener("pointerdown", leave);
      window.removeEventListener("keydown", leave);
      splash.classList.add("leaving");
      setTimeout(() => {
        splash.remove();
        resolve();
      }, FADE_MS);
    };

    const finished = (event: AnimationEvent): void => {
      if (event.animationName === LAST_ANIMATION) {
        timers.push(window.setTimeout(leave, HOLD_MS));
      }
    };

    splash.addEventListener("animationend", finished);
    splash.addEventListener("pointerdown", leave);
    window.addEventListener("keydown", leave);
    timers.push(window.setTimeout(leave, LATEST_MS));
    if (reducedMotion) {
      splash.classList.add("still");
      timers.push(window.setTimeout(leave, STILL_MS));
    } else {
      splash.classList.add("playing");
    }
  });
}

function prefersReducedMotion(): boolean {
  return window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}
