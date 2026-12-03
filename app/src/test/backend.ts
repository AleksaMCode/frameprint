// A stand-in for the app's Rust side in component tests. It answers the
// commands the window sends through Tauri's IPC mocks, and lets a test decide
// when each render reports progress, finishes or fails.

/* eslint-disable @typescript-eslint/prefer-promise-reject-errors -- Tauri
   commands reject with the value the Rust side returns (a string, or a
   RenderError object), never an Error; the fake must reject the same way. */

import type { Channel } from "@tauri-apps/api/core";
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import type {
  AboutInfo,
  Mode,
  Progress,
  RenderError,
  RenderRequest,
  RenderResult,
  SaveRequest,
} from "../lib/api";

/** A render the window asked for, still waiting for the test. */
export class PendingRender {
  readonly request: RenderRequest;
  readonly #channel: Channel<Progress>;
  readonly #resolve: (result: RenderResult) => void;
  readonly #reject: (error: RenderError) => void;
  readonly #finished: (mode: Mode) => void;

  constructor(
    request: RenderRequest,
    channel: Channel<Progress>,
    resolve: (result: RenderResult) => void,
    reject: (error: RenderError) => void,
    finished: (mode: Mode) => void,
  ) {
    this.request = request;
    this.#channel = channel;
    this.#resolve = resolve;
    this.#reject = reject;
    this.#finished = finished;
  }

  /** Sends a progress report, as the Rust side does through the channel. */
  progress(framesDone: number, framesExpected: number): void {
    this.#channel.onmessage({ framesDone, framesExpected });
  }

  /** Finishes with `colours`, in this render's mode. */
  finish(colours: string[], extra: Partial<RenderResult> = {}): void {
    this.#finished(this.request.mode);
    this.#resolve({
      colours,
      crop: null,
      durationMs: 2000,
      trim: null,
      mode: this.request.mode,
      ...extra,
    });
  }

  /** Fails with `message`. */
  fail(message: string): void {
    this.#reject({ kind: "failed", message });
  }

  /** Stops as a newer render or a cancel would make it. */
  cancelled(): void {
    this.#reject({ kind: "cancelled" });
  }
}

/** One command the window sent. */
export interface Call {
  cmd: string;
  args: Record<string, unknown>;
}

export const ABOUT: AboutInfo = {
  name: "frameprint",
  version: "1.0.0",
  commit: "72bc3d623c98",
  authors: ["Aleksa Majkić <aleksamcode@gmail.com>"],
  licence: "MIT",
  licenceText: "MIT License\n\nCopyright (c) 2026 Aleksa Majkić",
  repository: "https://github.com/AleksaMCode/frameprint",
  system: "windows x86_64",
  ffmpeg: {
    Ok: {
      version: "n9.1-7-gb19b76de55-20261130",
      path: "C:\\frameprint\\ffmpeg.exe",
      bundled: true,
      licence: "LGPL 3.0 or later",
    },
  },
  logFile: "~\\AppData\\Local\\frameprint\\logs\\frameprint.log",
  licences: "~\\AppData\\Local\\frameprint\\licenses",
  details: "frameprint 1.0.0 (commit 72bc3d623c98)\nSystem: windows x86_64",
};

export class FakeBackend {
  readonly calls: Call[] = [];
  readonly renders: PendingRender[] = [];
  /** Where FFmpeg is, or why it is missing. */
  ffmpeg: { path: string } | { missing: string } = { path: "C:\\frameprint\\ffmpeg.exe" };
  /** What the open and save dialogs return; null is a cancelled dialog. */
  openPath: string | null = "C:\\films\\film.mkv";
  savePath: string | null = "C:\\films\\film.png";
  /** Why saving fails, if it does. */
  saveError: string | null = null;
  /** While set, save waits for it before answering. */
  saveGate: Promise<void> | null = null;
  /** The mode of the latest finished render: what saving writes. */
  latestMode: Mode | null = null;
  about: AboutInfo = ABOUT;
  /** Why the About details fail, if they do. */
  aboutError: string | null = null;
  /** One gate per about call, in order: each answer waits for its gate. */
  aboutGates: Promise<void>[] = [];
  /** Why copying fails, if it does. */
  copyError: string | null = null;
  /** The last render number handed out. */
  job = 0;
  /** While set, begin_render waits for it before answering. */
  beginGate: Promise<void> | null = null;
  /** Why showing the log fails, if it does. */
  showLogError: string | null = null;
  /** Why showing the licence files fails, if it does. */
  showLicencesError: string | null = null;
  /** Why opening a link fails, if it does. */
  openLinkError: string | null = null;
  /** While set, opening a link, copying and showing the log or licences wait for it. */
  actionGate: Promise<void> | null = null;

  /** Replaces Tauri's IPC with this backend. */
  install(): void {
    mockWindows("main");
    mockIPC((cmd, args) => this.#handle(cmd, (args ?? {}) as Record<string, unknown>), {
      shouldMockEvents: true,
    });
  }

  /** Puts Tauri's IPC back. */
  uninstall(): void {
    clearMocks();
  }

  /** The commands sent with name `cmd`, oldest first. */
  sent(cmd: string): Record<string, unknown>[] {
    return this.calls.filter((call) => call.cmd === cmd).map((call) => call.args);
  }

  /** The newest render, failing the test when there is none. */
  get latest(): PendingRender {
    const render = this.renders.at(-1);
    if (render === undefined) {
      throw new Error("no render was requested");
    }
    return render;
  }

  /** Drops a file on the window, as the operating system would. */
  async drop(path: string): Promise<void> {
    const position = { x: 10, y: 10 };
    await emit("tauri://drag-enter", { paths: [path], position });
    await emit("tauri://drag-drop", { paths: [path], position });
  }

  /** Drags a file over the window without dropping it. */
  async dragOver(): Promise<void> {
    await emit("tauri://drag-enter", { paths: ["C:\\films\\film.mkv"], position: { x: 1, y: 1 } });
  }

  /** The file is dragged away again. */
  async dragLeave(): Promise<void> {
    await emit("tauri://drag-leave", null);
  }

  /** An action's answer: fails with `error` if set (as when it arrived), once the gate opens. */
  #action(error: string | null): Promise<null> {
    return (this.actionGate ?? Promise.resolve()).then(() =>
      error === null ? null : Promise.reject(error),
    );
  }

  #handle(cmd: string, args: Record<string, unknown>): unknown {
    this.calls.push({ cmd, args });
    switch (cmd) {
      case "ffmpeg_path":
        return "missing" in this.ffmpeg
          ? Promise.reject(this.ffmpeg.missing)
          : Promise.resolve(this.ffmpeg.path);
      case "begin_render": {
        // The number is handed out on arrival, as in the app; only the
        // answer may wait for the gate.
        this.job += 1;
        const job = this.job;
        return (this.beginGate ?? Promise.resolve()).then(() => job);
      }
      case "render":
        return new Promise<RenderResult>((resolve, reject) => {
          this.renders.push(
            new PendingRender(
              args.request as RenderRequest,
              args.onProgress as Channel<Progress>,
              resolve,
              reject,
              (mode) => {
                this.latestMode = mode;
              },
            ),
          );
        });
      case "cancel":
        return null;
      case "save": {
        const error = this.saveError;
        const path = (args.request as SaveRequest).path;
        // What is saved is fixed when the request arrives, as in the app.
        const saved = { format: path.slice(path.lastIndexOf(".") + 1), mode: this.latestMode };
        return (this.saveGate ?? Promise.resolve()).then(() =>
          error === null ? saved : Promise.reject(error),
        );
      }
      case "plugin:dialog|open":
        return this.openPath;
      case "plugin:dialog|save":
        return this.savePath;
      case "about": {
        // The answer is what the app knew when asked, sent when the gate opens.
        const info = this.about;
        const error = this.aboutError;
        return (this.aboutGates.shift() ?? Promise.resolve()).then(() =>
          error === null ? info : Promise.reject(error),
        );
      }
      case "copy_details":
        return this.#action(this.copyError);
      case "open_link":
        return this.#action(this.openLinkError);
      case "show_log":
        return this.#action(this.showLogError);
      case "show_licences":
        return this.#action(this.showLicencesError);
      case "plugin:log|log":
        return null;
      default:
        return Promise.reject(`the fake backend does not know ${cmd}`);
    }
  }
}

/* eslint-enable @typescript-eslint/prefer-promise-reject-errors -- end of the fake backend */
