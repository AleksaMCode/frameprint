<script lang="ts">
  import { open, save as saveDialog } from "@tauri-apps/plugin-dialog";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { onMount, untrack } from "svelte";
  import About from "./About.svelte";
  import * as api from "./lib/api";
  import { draw, type Layout } from "./lib/draw";
  import {
    fileName,
    formatDuration,
    isTimeOrEmpty,
    percent,
    saveName,
    uprightLabel,
  } from "./lib/format";
  import { FULL_ONLY, MODES, Pipeline, type Status } from "./lib/pipeline";
  import { checkSize, fitPreview, MAX_SIDE, sideValid } from "./lib/size";

  const VIDEO_EXTENSIONS = [
    "mkv",
    "mp4",
    "m4v",
    "mov",
    "avi",
    "webm",
    "wmv",
    "mpg",
    "mpeg",
    "ts",
    "m2ts",
    "flv",
    "ogv",
  ];

  let aboutOpen = $state(false);

  const LAYOUTS: { value: Layout; label: string }[] = [
    { value: "strip", label: "Strip · side by side" },
    { value: "strip-vertical", label: "Strip · top to bottom" },
    { value: "wheel", label: "Wheel · around a circle" },
    { value: "rings", label: "Rings · from the centre out" },
    { value: "rings-in", label: "Rings · from the edge in" },
    { value: "squares", label: "Squares · from the centre out" },
    { value: "squares-in", label: "Squares · from the edge in" },
    { value: "spiral", label: "Spiral · coiled from the centre" },
    { value: "grid", label: "Grid · rows read like text" },
    { value: "skyline", label: "Skyline · bars as tall as they're light" },
    { value: "waveform", label: "Waveform · the skyline mirrored" },
    { value: "sunburst", label: "Sunburst · the skyline around a circle" },
  ];

  const ROW_LENGTHS = [
    { value: 60, label: "1 minute" },
    { value: 120, label: "2 minutes" },
    { value: 300, label: "5 minutes" },
    { value: 600, label: "10 minutes" },
    { value: 900, label: "15 minutes" },
  ];

  /** The preset sizes, in pixels, for the preview's shape and to fill in a custom size. */
  const SIZES = [
    { value: "hd", label: "HD · 1920 × 1080", width: 1920, height: 1080 },
    { value: "4k", label: "4K · 3840 × 2160", width: 3840, height: 2160 },
    { value: "a3", label: "A3 print · 300 DPI", width: 4961, height: 3508 },
    { value: "a2", label: "A2 print · 300 DPI", width: 7016, height: 4961 },
    { value: "1080x1080", label: "Square · 1080 × 1080", width: 1080, height: 1080 },
    { value: "3000x3000", label: "Square · 3000 × 3000", width: 3000, height: 3000 },
  ] as const;
  const CUSTOM = "custom";

  // What to render.
  let input = $state<string | null>(null);
  let method = $state<api.Method>("average");
  let k = $state(5);
  let vibrance = $state(1);
  let crop = $state<api.CropChoice>("auto");
  let stripes = $state(1920);
  // The part of the video to use, as typed: empty for its start or end.
  let start = $state("");
  let end = $state("");
  /** Bumped to render the same video again, e.g. after a cancel. */
  let attempt = $state(0);
  // Whether the last run was stopped with Cancel: the pane then says so and
  // offers to render again. Cleared as soon as a new run starts.
  let cancelled = $state(false);
  // How to show and save it.
  let layout = $state<Layout>("strip");
  let hole = $state(20);
  let ringWidth = $state<"equal" | "area">("equal");
  // A rough barcode from keyframes before the full one; read when a render
  // starts, so changing it applies to the next render and starts none.
  let quickPreview = $state(true);
  let turns = $state(5);
  let rowSeconds = $state(300);
  let size = $state<string>("hd");
  // A custom size, used exactly as typed (not turned upright).
  let customWidth = $state<number | null>(1920);
  let customHeight = $state<number | null>(1080);

  let result = $state<api.RenderResult | null>(null);
  let status = $state<Status | null>(null);
  let error = $state("");
  let notice = $state("");
  let ffmpegMissing = $state("");
  let dragging = $state(false);
  let canvas = $state<HTMLCanvasElement | null>(null);
  let frame = $state<HTMLDivElement | null>(null);
  let frameWidth = $state(0);
  let frameHeight = $state(0);

  const pipeline = new Pipeline(api.render, {
    status: (next) => (status = next),
    result: (next) => (result = next),
    error: (message) => (error = message),
  });

  // Round layouts are square; the strip, squares, the grid and the skylines
  // take the size's shape.
  const FILLING: readonly Layout[] = [
    "strip",
    "strip-vertical",
    "squares",
    "squares-in",
    "grid",
    "skyline",
    "waveform",
  ];
  // A vertical strip turns a landscape preset upright, as it is saved; a
  // custom size keeps the shape it was given.
  const upright = $derived(layout === "strip-vertical");
  const custom = $derived(size === CUSTOM);
  const customCheck = $derived(checkSize(customWidth, customHeight));
  const sizeValid = $derived(!custom || (customCheck.width && customCheck.height));
  const preset = $derived(SIZES.find((option) => option.value === size) ?? SIZES[0]);
  const sizeRatio = $derived(
    custom
      ? sideValid(customWidth) && sideValid(customHeight)
        ? customWidth / customHeight
        : 16 / 9
      : preset.width / preset.height,
  );
  const ratio = $derived(
    FILLING.includes(layout)
      ? upright && !custom
        ? Math.min(sizeRatio, 1 / sizeRatio)
        : sizeRatio
      : 1,
  );
  const stripesValid = $derived(Number.isInteger(stripes) && stripes >= 1 && stripes <= 100_000);
  const startValid = $derived(isTimeOrEmpty(start));
  const endValid = $derived(isTimeOrEmpty(end));
  const advancedValid = $derived(stripesValid && startValid && endValid);

  // Re-render when the video or a setting that changes the colours changes
  // (layout, hole, ring width, turns, row length and size only redraw). The run for the old values stops at
  // once, so nothing from it shows; only starting the new one waits a moment,
  // so dragging a slider or typing a number starts one render, not one per
  // step.
  $effect(() => {
    // eslint-disable-next-line @typescript-eslint/no-meaningless-void-operator -- reading attempt makes this effect depend on it, so choosing the same video again starts a new run
    void attempt;
    const request =
      input !== null && advancedValid
        ? { input, stripes, method, k, vibrance, crop, start: start.trim(), end: end.trim() }
        : null;
    untrack(() => {
      void stop();
    });
    if (request === null) {
      return;
    }
    const timer = setTimeout(() => {
      error = "";
      notice = "";
      cancelled = false;
      void pipeline.run(request, quickPreview ? MODES : FULL_ONLY);
    }, 250);
    return () => {
      clearTimeout(timer);
    };
  });

  // Fit the preview into its frame at the chosen shape, at full pixel
  // density, and draw it.
  $effect(() => {
    if (canvas === null) {
      return;
    }
    const fit = fitPreview(frameWidth, frameHeight, ratio, window.devicePixelRatio || 1);
    canvas.style.width = `${String(fit.width)}px`;
    canvas.style.height = `${String(fit.height)}px`;
    canvas.width = fit.pixelWidth;
    canvas.height = fit.pixelHeight;
    const context = canvas.getContext("2d");
    if (context !== null && result !== null) {
      draw(context, result.colours, layout, {
        hole,
        equalArea: ringWidth === "area",
        turns,
        rowSeconds,
        durationMs: result.durationMs,
      });
    }
  });

  onMount(() => {
    api.ffmpegPath().catch((reason: unknown) => (ffmpegMissing = api.errorMessage(reason)));
    const observer = new ResizeObserver(([entry]) => {
      if (entry !== undefined) {
        frameWidth = entry.contentRect.width;
        frameHeight = entry.contentRect.height;
      }
    });
    if (frame !== null) {
      observer.observe(frame);
    }
    const unlisten = getCurrentWebview().onDragDropEvent((event) => {
      if (event.payload.type === "over" || event.payload.type === "enter") {
        dragging = true;
      } else if (event.payload.type === "drop") {
        dragging = false;
        const [path] = event.payload.paths;
        if (path !== undefined) {
          choose(path);
        }
      } else {
        dragging = false;
      }
    });
    return () => {
      observer.disconnect();
      void unlisten.then((stop) => {
        stop();
      });
    };
  });

  /**
   * Renders `path`. Choosing the video already shown renders it again when
   * nothing is running (after a cancel or a failure), and leaves a running
   * render alone.
   */
  function choose(path: string): void {
    if (path !== input) {
      result = null;
      cancelled = false;
      input = path;
    } else if (!pipeline.running) {
      attempt += 1;
    }
  }

  async function openVideo(): Promise<void> {
    const path = await open({
      multiple: false,
      directory: false,
      filters: [
        { name: "Videos", extensions: VIDEO_EXTENSIONS },
        { name: "All files", extensions: ["*"] },
      ],
    });
    if (path !== null) {
      choose(path);
    }
  }

  /** Stops the current run, and its work in the app if it was still going. */
  async function stop(): Promise<void> {
    if (pipeline.stop()) {
      await api.cancel();
    }
  }

  /** Cancel: stops the run and says so, offering to render again. */
  function cancel(): void {
    cancelled = true;
    void stop();
  }

  /** Renders the video shown again, with the current settings. */
  function renderAgain(): void {
    attempt += 1;
  }

  /**
   * Picks a size; choosing Custom… fills its fields with the size it replaces,
   * as that size was shown (upright for a vertical strip).
   */
  function chooseSize(next: string): void {
    if (next === CUSTOM && !custom) {
      const turn = upright && preset.width > preset.height;
      customWidth = turn ? preset.height : preset.width;
      customHeight = turn ? preset.width : preset.height;
    }
    size = next;
  }

  async function saveAs(extension: "png" | "svg" | "json"): Promise<void> {
    if (input === null || result === null) {
      return;
    }
    const names = { png: "PNG image", svg: "SVG drawing", json: "Stripe data (JSON)" };
    const path = await saveDialog({
      defaultPath: saveName(input, extension),
      filters: [{ name: names[extension], extensions: [extension] }],
    });
    if (path === null) {
      return;
    }
    error = "";
    notice = "Saving…";
    try {
      // Described from what was saved, not from `result`: another video or a
      // newer render may be showing by the time saving finishes.
      const saved = await api.save({
        path,
        layout,
        hole,
        equalArea: ringWidth === "area",
        turns,
        rowSeconds,
        size: custom ? `${String(customWidth)}x${String(customHeight)}` : size,
      });
      const preview =
        saved.mode === "quick" ? " (from the quick preview; the full render isn't finished)" : "";
      notice = `Saved ${fileName(path)}${preview}`;
    } catch (reason) {
      notice = "";
      error = api.errorMessage(reason);
    }
  }

  /** Shows the log, where a failure's details are; if even that fails, says so. */
  function showLog(): void {
    api.showLog().catch((reason: unknown) => {
      error = `${error} (the log could not be shown: ${api.errorMessage(reason)})`;
    });
  }

  function describe(current: Status): string {
    const name = current.mode === "quick" ? "Quick preview" : "Full render";
    if (!current.decoding) {
      return current.mode === "quick" ? "Reading the video…" : `${name}: starting…`;
    }
    return `${name}: ${percent(current.framesDone, current.framesExpected)}%`;
  }
</script>

<main class:dragging>
  <aside>
    <header>
      <h1>frameprint</h1>
      <p class="tagline">A whole film in one image.</p>
    </header>

    <button class="primary" type="button" onclick={openVideo}>Open video…</button>
    <p class="hint">or drop a video on the window</p>

    {#if input !== null}
      <p class="file" title={input}>{fileName(input)}</p>
    {/if}

    <fieldset>
      <legend>Colours</legend>
      <label>
        Stripe colour
        <select bind:value={method}>
          <option value="average">Average</option>
          <option value="dominant">Dominant</option>
        </select>
      </label>
      {#if method === "dominant"}
        <label for="clusters">
          Clusters <output>{k}</output>
          <input id="clusters" type="range" min="3" max="8" step="1" bind:value={k} />
        </label>
        <label for="vibrance">
          Vibrance <output>{vibrance.toFixed(1)}</output>
          <input id="vibrance" type="range" min="0" max="3" step="0.1" bind:value={vibrance} />
        </label>
      {/if}
      <label>
        Black bars
        <select bind:value={crop}>
          <option value="auto">Crop automatically</option>
          <option value="off">Keep</option>
        </select>
      </label>
    </fieldset>

    <fieldset>
      <legend>Layout</legend>
      <label>
        Shape
        <select bind:value={layout}>
          {#each LAYOUTS as option (option.value)}
            <option value={option.value}>{option.label}</option>
          {/each}
        </select>
      </label>
      {#if layout === "wheel" || layout === "sunburst"}
        <label for="hole">
          Hole <output>{hole}%</output>
          <input id="hole" type="range" min="0" max="90" step="1" bind:value={hole} />
        </label>
      {/if}
      {#if layout === "rings" || layout === "rings-in"}
        <label
          title="Equal area: every ring covers as much of the image, so the outer rings, the end of the film or its start, don't take up most of it"
        >
          Ring width
          <select bind:value={ringWidth}>
            <option value="equal">Equal</option>
            <option value="area">Equal area</option>
          </select>
        </label>
      {/if}
      {#if layout === "spiral"}
        <label for="turns">
          Turns <output>{turns}</output>
          <input id="turns" type="range" min="1" max="20" step="1" bind:value={turns} />
        </label>
      {/if}
      {#if layout === "grid"}
        <label>
          Row length
          <select bind:value={rowSeconds}>
            {#each ROW_LENGTHS as option (option.value)}
              <option value={option.value}>{option.label}</option>
            {/each}
          </select>
        </label>
      {/if}
    </fieldset>

    <!-- Collapsed at first; its heading turns red when a value inside it is
         invalid, since that stops renders even while it is closed. -->
    <details class="advanced">
      <summary class:invalid={!advancedValid}>Advanced</summary>
      <div class="fields">
        <label>
          Stripes
          <input
            type="number"
            min="1"
            max="100000"
            step="1"
            bind:value={stripes}
            class:invalid={!stripesValid}
          />
        </label>
        <label title="Where to start, e.g. 1:30 or 90s, to skip logos before the film">
          Start
          <input
            type="text"
            placeholder="0:00"
            spellcheck="false"
            autocomplete="off"
            bind:value={start}
            class:invalid={!startValid}
          />
        </label>
        <label title="Where to stop, e.g. 2:27:59, or -5s for five seconds before the end">
          End
          <input
            type="text"
            placeholder="the end"
            spellcheck="false"
            autocomplete="off"
            bind:value={end}
            class:invalid={!endValid}
          />
        </label>
        <label
          class="check"
          title="Show a rough barcode from keyframes within seconds, then replace it with the full one. Off: wait for the full one only."
        >
          <input type="checkbox" bind:checked={quickPreview} />
          Quick preview first
        </label>
      </div>
    </details>

    <fieldset>
      <legend>Save</legend>
      <label>
        Size
        <select
          value={size}
          onchange={(event) => {
            chooseSize(event.currentTarget.value);
          }}
        >
          {#each SIZES as option (option.value)}
            <option value={option.value}>
              {upright ? uprightLabel(option.label) : option.label}
            </option>
          {/each}
          <option value={CUSTOM}>Custom…</option>
        </select>
      </label>
      {#if custom}
        <label>
          Width
          <input
            type="number"
            min="1"
            max={MAX_SIDE}
            step="1"
            bind:value={customWidth}
            class:invalid={!customCheck.width}
          />
        </label>
        <label>
          Height
          <input
            type="number"
            min="1"
            max={MAX_SIDE}
            step="1"
            bind:value={customHeight}
            class:invalid={!customCheck.height}
          />
        </label>
        {#if customCheck.tooLarge}
          <p class="size-note">at most 100 million pixels</p>
        {/if}
      {/if}
      <div class="save">
        <button
          type="button"
          disabled={result === null || !sizeValid}
          onclick={() => saveAs("png")}
        >
          PNG
        </button>
        <button
          type="button"
          disabled={result === null || !sizeValid}
          onclick={() => saveAs("svg")}
        >
          SVG
        </button>
        <button
          type="button"
          disabled={result === null || !sizeValid}
          onclick={() => saveAs("json")}
        >
          JSON
        </button>
      </div>
    </fieldset>

    <footer class="sidebar-footer">
      <button
        type="button"
        class="link"
        onclick={() => {
          aboutOpen = true;
        }}
      >
        About frameprint
      </button>
    </footer>
  </aside>

  <About bind:open={aboutOpen} />

  <section class="preview">
    {#if ffmpegMissing}
      <p class="banner error">FFmpeg was not found, so videos can't be read: {ffmpegMissing}</p>
    {/if}

    <div class="frame" bind:this={frame}>
      {#if result === null}
        <div class="empty">
          {#if input === null}
            <p>Open or drop a video to see its barcode.</p>
          {:else if cancelled}
            <p>Rendering cancelled.</p>
            <button type="button" onclick={renderAgain}>Render again</button>
            <p class="hint-small">Changing a colour setting starts it again too.</p>
          {/if}
        </div>
      {/if}
      <canvas bind:this={canvas} class:hidden={result === null} aria-label="Barcode preview"
      ></canvas>
    </div>

    <footer>
      {#if status !== null}
        <div class="progress">
          <span>{describe(status)}</span>
          <progress
            max="100"
            value={status.decoding ? percent(status.framesDone, status.framesExpected) : undefined}
          ></progress>
          <button type="button" onclick={cancel}>Cancel</button>
        </div>
      {/if}
      {#if error}
        <p class="error">
          <span>{error}</span>
          <button
            type="button"
            class="link after-text"
            onclick={() => {
              showLog();
            }}
          >
            Show log
          </button>
        </p>
      {:else if notice}
        <p class="notice">{notice}</p>
      {/if}
      <!-- Apart from the lines above: a save's result, kept until the next
           render, must not hide that this one was cancelled, or the way to
           render it again. -->
      {#if cancelled && result !== null && status === null}
        <p class="notice">
          <span>
            Rendering cancelled · showing {result.mode === "quick"
              ? "the quick preview"
              : "the barcode from before"}
          </span>
          <button type="button" class="link after-text" onclick={renderAgain}>Render again</button>
        </p>
      {/if}
      {#if result !== null}
        <p class="details">
          {result.mode === "quick" ? "Quick preview" : "Full render"} · {result.colours.length} stripes
          ·
          {result.trim === null
            ? formatDuration(result.durationMs)
            : `${formatDuration(result.trim[0])} to ${formatDuration(result.trim[1])}`} · {result.crop ===
          null
            ? "no crop"
            : `crop ${result.crop}`}
        </p>
      {/if}
    </footer>
  </section>
</main>
