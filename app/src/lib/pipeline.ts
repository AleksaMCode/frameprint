// Runs a quick keyframe preview, then the full render that replaces it (or
// only the full render, when asked).
// Starting again, or stopping, makes everything from the older run silent:
// its progress, results and errors are dropped.

import {
  errorMessage,
  isCancelled,
  type Mode,
  type Progress,
  type RenderRequest,
  type RenderResult,
} from "./api";

/** What is being computed, and how far it has got. */
export interface Status {
  mode: Mode;
  framesDone: number;
  framesExpected: number;
  /** False until decoding starts (probing and crop detection come first). */
  decoding: boolean;
}

export interface PipelineEvents {
  status(status: Status | null): void;
  result(result: RenderResult): void;
  error(message: string): void;
}

export type RenderFunction = (
  request: RenderRequest,
  onProgress: (progress: Progress) => void,
  /** False once the run has been replaced or stopped. */
  wanted: () => boolean,
) => Promise<RenderResult>;

/** The modes run, in order, with the quick preview first. */
export const MODES: readonly Mode[] = ["quick", "full"];

/** The modes run without the quick preview. */
export const FULL_ONLY: readonly Mode[] = ["full"];

export class Pipeline {
  readonly #render: RenderFunction;
  readonly #events: PipelineEvents;
  #generation = 0;
  #running = false;

  constructor(render: RenderFunction, events: PipelineEvents) {
    this.#render = render;
    this.#events = events;
  }

  /**
   * Renders `request` in each of `modes` in turn, quickly then fully by
   * default, replacing any earlier run.
   */
  async run(request: Omit<RenderRequest, "mode">, modes: readonly Mode[] = MODES): Promise<void> {
    this.#generation += 1;
    const mine = this.#generation;
    const current = (): boolean => mine === this.#generation;
    this.#running = true;
    try {
      await this.#modes(request, modes, current);
    } finally {
      if (current()) {
        this.#running = false;
      }
    }
  }

  async #modes(
    request: Omit<RenderRequest, "mode">,
    modes: readonly Mode[],
    current: () => boolean,
  ): Promise<void> {
    for (const mode of modes) {
      this.#events.status({ mode, framesDone: 0, framesExpected: 0, decoding: false });
      try {
        const result = await this.#render(
          { ...request, mode },
          (progress) => {
            if (current()) {
              this.#events.status({ mode, ...progress, decoding: true });
            }
          },
          current,
        );
        if (!current()) {
          return;
        }
        this.#events.result(result);
      } catch (error) {
        if (current() && !isCancelled(error)) {
          this.#events.status(null);
          this.#events.error(errorMessage(error));
        }
        return;
      }
    }
    this.#events.status(null);
  }

  /** True while a run is going (not finished, failed, replaced or stopped). */
  get running(): boolean {
    return this.#running;
  }

  /**
   * Silences the current run: nothing more from it is shown. Returns whether
   * one was still going, in which case the caller also cancels it in the app.
   */
  stop(): boolean {
    const running = this.#running;
    this.#running = false;
    this.#generation += 1;
    this.#events.status(null);
    return running;
  }
}
