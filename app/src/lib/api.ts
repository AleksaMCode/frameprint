// Typed calls to the app's Rust commands. The shapes match
// src-tauri/src/protocol.rs.

import { Channel, invoke } from "@tauri-apps/api/core";
import type { Layout } from "./draw";

export type Mode = "quick" | "full";
export type Method = "average" | "dominant";
export type CropChoice = "auto" | "off";

export interface RenderRequest {
  input: string;
  mode: Mode;
  stripes: number;
  method: Method;
  k: number;
  vibrance: number;
  crop: CropChoice;
  /** Where to start, as typed (see `parseTime`); empty for the beginning. */
  start: string;
  /** Where to stop, as typed; empty for the end. */
  end: string;
}

export interface RenderResult {
  colours: string[];
  crop: string | null;
  /** Length of the part of the video used. */
  durationMs: number;
  /** Where that part starts and ends, in milliseconds, when trimmed. */
  trim: [number, number] | null;
  mode: Mode;
}

export type RenderError = { kind: "cancelled" } | { kind: "failed"; message: string };

export interface Progress {
  framesDone: number;
  framesExpected: number;
}

export interface SaveRequest {
  path: string;
  layout: Layout;
  hole: number;
  /** Rings that each cover the same area, rather than being as wide. */
  equalArea: boolean;
  turns: number;
  rowSeconds: number;
  size: string;
}

/**
 * Computes a barcode, replacing any render in progress. Rejects with a
 * {@link RenderError}.
 *
 * The app first numbers the render (which stops older ones), in the order
 * requests arrive, then computes it. `wanted` is asked in between: when the
 * caller has moved on meanwhile, the render is never sent.
 */
export async function render(
  request: RenderRequest,
  onProgress: (progress: Progress) => void,
  wanted: () => boolean = () => true,
): Promise<RenderResult> {
  const job = await invoke<number>("begin_render");
  if (!wanted()) {
    // eslint-disable-next-line @typescript-eslint/only-throw-error -- the same RenderError a cancelled render rejects with from Rust
    throw { kind: "cancelled" } satisfies RenderError;
  }
  const channel = new Channel<Progress>();
  channel.onmessage = onProgress;
  return invoke<RenderResult>("render", { job, request, onProgress: channel });
}

/** Stops the render in progress, if any. */
export function cancel(): Promise<void> {
  return invoke("cancel");
}

/** What was saved; the window may show a newer barcode by then. */
export interface SaveResult {
  /** The format's extension. */
  format: "png" | "svg" | "json";
  /** Whether the saved barcode was the quick or the full render. */
  mode: Mode;
}

/** Saves the latest barcode, and says what was saved. */
export function save(request: SaveRequest): Promise<SaveResult> {
  return invoke<SaveResult>("save", { request });
}

/** Where ffmpeg is; rejects with the reason it cannot be found. */
export function ffmpegPath(): Promise<string> {
  return invoke<string>("ffmpeg_path");
}

/** True for the error a replaced or cancelled render rejects with. */
export function isCancelled(error: unknown): boolean {
  return (
    typeof error === "object" && error !== null && "kind" in error && error.kind === "cancelled"
  );
}

/** A readable message for any rejection. */
export function errorMessage(error: unknown): string {
  if (typeof error === "string") {
    return error;
  }
  if (
    typeof error === "object" &&
    error !== null &&
    "message" in error &&
    typeof error.message === "string"
  ) {
    return error.message;
  }
  return String(error);
}

/** The FFmpeg in use, as the About panel shows it. */
export interface FfmpegInfo {
  version: string;
  path: string;
  bundled: boolean;
  licence: string;
}

/** Everything the About panel shows. The shapes match src-tauri/src/about.rs. */
export interface AboutInfo {
  name: string;
  version: string;
  commit: string | null;
  authors: string[];
  licence: string;
  licenceText: string;
  repository: string;
  system: string;
  /** The FFmpeg in use, or why none was found. */
  ffmpeg: { Ok: FfmpegInfo } | { Err: string };
  /** The log file, with the home folder as ~; null when there is no folder for it. */
  logFile: string | null;
  /** The folder of licence files shipped with the app; null in development builds. */
  licences: string | null;
  /** All of it as plain text, for bug reports. */
  details: string;
}

/** A page the About panel may open; the app knows their addresses. */
export type Link = "repository" | "issues" | "ffmpegSource" | "ffmpegLicence";

/** What the About panel shows. */
export function about(): Promise<AboutInfo> {
  return invoke<AboutInfo>("about");
}

/** Copies the About panel's details to the clipboard. */
export function copyDetails(): Promise<void> {
  return invoke("copy_details");
}

/** Opens one of the About panel's pages in the default browser. */
export function openLink(link: Link): Promise<void> {
  return invoke("open_link", { link });
}

/** Shows the log file in the file manager. */
export function showLog(): Promise<void> {
  return invoke("show_log");
}

/** Opens the folder of licence files in the file manager. */
export function showLicences(): Promise<void> {
  return invoke("show_licences");
}
