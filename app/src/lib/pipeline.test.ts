import { describe, expect, it } from "vitest";
import type { Progress, RenderRequest, RenderResult } from "./api";
import { FULL_ONLY, Pipeline, type PipelineEvents, type Status } from "./pipeline";

const REQUEST: Omit<RenderRequest, "mode"> = {
  input: "film.mkv",
  stripes: 4,
  method: "average",
  k: 5,
  vibrance: 1,
  crop: "auto",
  start: "",
  end: "",
};

function result(mode: "quick" | "full", colour: string): RenderResult {
  return { colours: [colour], crop: null, durationMs: 1000, trim: null, mode };
}

/** A render whose calls finish when the test says so. */
class FakeRender {
  calls: {
    request: RenderRequest;
    progress: (p: Progress) => void;
    wanted: () => boolean;
    finish: (r: RenderResult) => void;
    fail: (e: unknown) => void;
  }[] = [];

  readonly render = (
    request: RenderRequest,
    progress: (p: Progress) => void,
    wanted: () => boolean,
  ): Promise<RenderResult> =>
    new Promise((finish, fail) => {
      this.calls.push({ request, progress, wanted, finish, fail });
    });
}

/** Lets awaited promises settle. */
const settle = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 0));

function recorder(): PipelineEvents & {
  statuses: (Status | null)[];
  results: RenderResult[];
  errors: string[];
} {
  const events = {
    statuses: [] as (Status | null)[],
    results: [] as RenderResult[],
    errors: [] as string[],
    status: (s: Status | null) => events.statuses.push(s),
    result: (r: RenderResult) => events.results.push(r),
    error: (m: string) => events.errors.push(m),
  };
  return events;
}

describe("Pipeline", () => {
  it("shows the quick preview, then the full render", async () => {
    const fake = new FakeRender();
    const events = recorder();
    const done = new Pipeline(fake.render, events).run(REQUEST);
    await settle();
    expect(fake.calls.map((c) => c.request.mode)).toEqual(["quick"]);
    expect(fake.calls[0]?.request).toEqual({ ...REQUEST, mode: "quick" });
    fake.calls[0]?.progress({ framesDone: 2, framesExpected: 4 });
    fake.calls[0]?.finish(result("quick", "#ff0000"));
    await settle();
    expect(fake.calls.map((c) => c.request.mode)).toEqual(["quick", "full"]);
    fake.calls[1]?.finish(result("full", "#0000ff"));
    await done;
    expect(events.results.map((r) => r.mode)).toEqual(["quick", "full"]);
    expect(events.statuses).toEqual([
      { mode: "quick", framesDone: 0, framesExpected: 0, decoding: false },
      { mode: "quick", framesDone: 2, framesExpected: 4, decoding: true },
      { mode: "full", framesDone: 0, framesExpected: 0, decoding: false },
      null,
    ]);
    expect(events.errors).toEqual([]);
  });

  it("goes straight to the full render without the quick preview", async () => {
    const fake = new FakeRender();
    const events = recorder();
    const pipeline = new Pipeline(fake.render, events);
    const done = pipeline.run(REQUEST, FULL_ONLY);
    await settle();
    expect(fake.calls.map((call) => call.request.mode)).toEqual(["full"]);
    expect(events.statuses).toEqual([
      { mode: "full", framesDone: 0, framesExpected: 0, decoding: false },
    ]);
    fake.calls[0]?.finish(result("full", "#0000ff"));
    await done;
    expect(events.results).toEqual([result("full", "#0000ff")]);
    expect(events.statuses.at(-1)).toBeNull();
    expect(fake.calls).toHaveLength(1);
    expect(pipeline.running).toBe(false);
  });

  it("drops everything from a run that was replaced", async () => {
    const fake = new FakeRender();
    const events = recorder();
    const pipeline = new Pipeline(fake.render, events);
    void pipeline.run(REQUEST);
    await settle();
    void pipeline.run({ ...REQUEST, stripes: 8 });
    await settle();
    const [stale, fresh] = fake.calls;
    stale?.progress({ framesDone: 1, framesExpected: 4 });
    stale?.finish(result("quick", "#ff0000"));
    fresh?.finish(result("quick", "#00ff00"));
    await settle();
    expect(events.results).toEqual([result("quick", "#00ff00")]);
    expect(events.statuses.filter((s) => s?.framesDone === 1)).toEqual([]);
    // Only the fresh run went on to the full render.
    expect(fake.calls.map((c) => [c.request.mode, c.request.stripes])).toEqual([
      ["quick", 4],
      ["quick", 8],
      ["full", 8],
    ]);
  });

  it("reports failures but not cancellations", async () => {
    const fake = new FakeRender();
    const events = recorder();
    const pipeline = new Pipeline(fake.render, events);
    const failed = pipeline.run(REQUEST);
    await settle();
    fake.calls[0]?.fail({ kind: "failed", message: "ffprobe failed" });
    await failed;
    expect(events.errors).toEqual(["ffprobe failed"]);
    expect(events.statuses.at(-1)).toBeNull();
    expect(fake.calls).toHaveLength(1);

    const cancelled = pipeline.run(REQUEST);
    await settle();
    fake.calls[1]?.fail({ kind: "cancelled" });
    await cancelled;
    expect(events.errors).toEqual(["ffprobe failed"]);
  });

  it("goes quiet when stopped", async () => {
    const fake = new FakeRender();
    const events = recorder();
    const pipeline = new Pipeline(fake.render, events);
    const run = pipeline.run(REQUEST);
    await settle();
    pipeline.stop();
    expect(events.statuses.at(-1)).toBeNull();
    fake.calls[0]?.fail({ kind: "failed", message: "killed" });
    await run;
    expect(events.errors).toEqual([]);
    expect(events.results).toEqual([]);
  });

  it("tells the render whether its run is still wanted", async () => {
    const fake = new FakeRender();
    const pipeline = new Pipeline(fake.render, recorder());
    void pipeline.run(REQUEST);
    await settle();
    const first = fake.calls[0];
    expect(first?.wanted()).toBe(true);
    pipeline.stop();
    expect(first?.wanted()).toBe(false);

    void pipeline.run(REQUEST);
    await settle();
    const second = fake.calls[1];
    expect(second?.wanted()).toBe(true);
    void pipeline.run(REQUEST);
    expect(second?.wanted()).toBe(false);
  });

  it("says whether stopping cut a run short", async () => {
    const fake = new FakeRender();
    const pipeline = new Pipeline(fake.render, recorder());
    expect(pipeline.running).toBe(false);
    expect(pipeline.stop()).toBe(false);

    const done = pipeline.run(REQUEST);
    await settle();
    expect(pipeline.running).toBe(true);
    expect(pipeline.stop()).toBe(true);
    expect(pipeline.running).toBe(false);
    expect(pipeline.stop()).toBe(false);
    fake.calls[0]?.fail({ kind: "cancelled" });
    await done;

    const finished = pipeline.run(REQUEST);
    await settle();
    fake.calls[1]?.finish(result("quick", "#ff0000"));
    await settle();
    fake.calls[2]?.finish(result("full", "#ff0000"));
    await finished;
    expect(pipeline.running).toBe(false);
    expect(pipeline.stop()).toBe(false);

    // A replaced run leaves the newer one going.
    void pipeline.run(REQUEST);
    void pipeline.run(REQUEST);
    await settle();
    fake.calls[3]?.fail({ kind: "cancelled" });
    await settle();
    expect(pipeline.stop()).toBe(true);
  });
});
