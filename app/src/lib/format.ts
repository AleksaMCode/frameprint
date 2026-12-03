// Text shown in the window.

/** A duration as `h:mm:ss`, or `m:ss` under an hour. */
export function formatDuration(ms: number): string {
  const total = Math.round(ms / 1000);
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const seconds = String(total % 60).padStart(2, "0");
  return hours > 0
    ? `${hours}:${String(minutes).padStart(2, "0")}:${seconds}`
    : `${minutes}:${seconds}`;
}

/** Seconds with up to three decimals, in milliseconds. */
function secondsMs(text: string): number | null {
  const match = /^(\d+)(?:\.(\d{1,3}))?$/.exec(text);
  if (match === null) {
    return null;
  }
  return Number(match[1]) * 1000 + Number((match[2] ?? "").padEnd(3, "0"));
}

/**
 * A time as the app's Start and End fields take it, as the Rust side reads
 * it: a clock (`1:23:45`, `83:45`, `0:05.5`), units (`1h23m45s`, `90s`,
 * `5m`) or plain seconds (`90`), with a minus for a time before the end
 * (`-5s`). `null` if it is not a time.
 */
export function parseTime(text: string): { fromEnd: boolean; ms: number } | null {
  let time = text.trim().toLowerCase();
  const fromEnd = time.startsWith("-");
  if (fromEnd) {
    time = time.slice(1);
  }
  let ms: number | null;
  if (time.includes(":")) {
    const parts = time.split(":");
    const secs = secondsMs(parts.pop() ?? "");
    const whole = parts.map((part) => (/^\d+$/.test(part) ? Number(part) : Number.NaN));
    const hours = whole.length === 2 ? (whole[0] ?? Number.NaN) : 0;
    const minutes = whole.at(-1) ?? Number.NaN;
    if (
      secs === null ||
      secs >= 60_000 ||
      whole.length > 2 ||
      Number.isNaN(hours) ||
      Number.isNaN(minutes) ||
      (whole.length === 2 && minutes >= 60)
    ) {
      return null;
    }
    ms = (hours * 60 + minutes) * 60_000 + secs;
  } else if (/[hms]$/.test(time)) {
    const match = /^(?:(\d+)h)?(?:(\d+)m)?(?:(\d+(?:\.\d{1,3})?)s)?$/.exec(time);
    if (match === null) {
      return null;
    }
    const [, hours = "0", minutes = "0", secs = "0"] = match;
    ms = Number(hours) * 3_600_000 + Number(minutes) * 60_000 + (secondsMs(secs) ?? 0);
  } else {
    ms = secondsMs(time);
  }
  return ms === null ? null : { fromEnd, ms };
}

/** True when `text` is empty or a time (see {@link parseTime}). */
export function isTimeOrEmpty(text: string): boolean {
  return text.trim() === "" || parseTime(text) !== null;
}

/**
 * A size's menu label turned upright, as a vertical strip draws it: the
 * larger number of `W × H` second (`HD · 1920 × 1080` becomes
 * `HD · 1080 × 1920`). Labels without both numbers stay as they are.
 */
export function uprightLabel(label: string): string {
  return label.replace(/(\d+) × (\d+)/, (whole, width: string, height: string) =>
    Number(width) > Number(height) ? `${height} × ${width}` : whole,
  );
}

/** Progress as a whole percentage, 0 to 100. */
export function percent(done: number, expected: number): number {
  if (expected <= 0) {
    return 100;
  }
  return Math.min(100, Math.floor((done * 100) / expected));
}

/** The file name of `path`, with either kind of separator. */
export function fileName(path: string): string {
  return path.split(/[\\/]/).at(-1) ?? path;
}

/** A name for saving: the video's name with `extension` instead of its own. */
export function saveName(input: string, extension: string): string {
  const name = fileName(input);
  const dot = name.lastIndexOf(".");
  const stem = dot > 0 ? name.slice(0, dot) : name;
  return `${stem}.${extension}`;
}

/** An author written as `Name <email>`, split into its parts. */
export function splitAuthor(author: string): { name: string; email: string | null } {
  const match = /^(.*?)\s*<([^<>]+)>$/.exec(author.trim());
  if (match === null) {
    return { name: author.trim(), email: null };
  }
  return { name: match[1] ?? "", email: match[2] ?? null };
}
