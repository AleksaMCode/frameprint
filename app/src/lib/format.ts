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
