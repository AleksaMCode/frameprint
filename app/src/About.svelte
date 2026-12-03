<script lang="ts">
  import icon from "../src-tauri/icons/128x128.png";
  import { SHOW_LOADING_AFTER_MS } from "./lib/about";
  import * as api from "./lib/api";
  import { splitAuthor } from "./lib/format";

  /** Whether the panel is open; it sets this back to false when closed. */
  let { open = $bindable(false) }: { open: boolean } = $props();

  let dialog: HTMLDialogElement | null = $state(null);
  let info: api.AboutInfo | null = $state(null);
  let error = $state("");
  let showLicence = $state(false);
  let copied = $state("");
  /** Numbers each load, so only the latest one's answer is shown. */
  let latestLoad = 0;

  $effect(() => {
    if (dialog === null) {
      return;
    }
    if (open && !dialog.open) {
      open_(dialog);
    } else if (!open) {
      // Also stops an opening still waiting to be shown.
      latestLoad += 1;
      if (dialog.open) {
        dialog.close();
      }
    }
  });

  /**
   * Loads the details, and shows the panel when they arrive or after
   * SHOW_LOADING_AFTER_MS, whichever is first, unless it was closed
   * meanwhile.
   */
  function open_(panel: HTMLDialogElement): void {
    const loading = load();
    const mine = latestLoad;
    const show = (): void => {
      if (mine === latestLoad && !panel.open) {
        panel.showModal();
      }
    };
    const timer = setTimeout(show, SHOW_LOADING_AFTER_MS);
    void loading.then(() => {
      clearTimeout(timer);
      show();
    });
  }

  /**
   * Fresh details on every opening: FFmpeg may have changed. The last
   * opening's details are cleared meanwhile, and an answer from an earlier
   * opening that arrives late is ignored.
   */
  async function load(): Promise<void> {
    latestLoad += 1;
    const mine = latestLoad;
    info = null;
    showLicence = false;
    copied = "";
    error = "";
    try {
      const answer = await api.about();
      if (mine === latestLoad) {
        info = answer;
      }
    } catch (reason) {
      if (mine === latestLoad) {
        error = api.errorMessage(reason);
      }
    }
  }

  function close(): void {
    open = false;
  }

  /**
   * Whether the panel is still showing the opening an action started in.
   * An action may answer after the panel was closed and opened again; its
   * feedback then belongs to details no longer shown, and is dropped.
   */
  function thisOpening(): () => boolean {
    const mine = latestLoad;
    return () => mine === latestLoad;
  }

  function openLink(link: api.Link): void {
    const current = thisOpening();
    api.openLink(link).catch((reason: unknown) => {
      if (current()) {
        error = api.errorMessage(reason);
      }
    });
  }

  /** Runs a file manager action; its failure is shown while this opening lasts. */
  function act(action: () => Promise<void>): void {
    const current = thisOpening();
    action().catch((reason: unknown) => {
      if (current()) {
        error = api.errorMessage(reason);
      }
    });
  }

  async function copyDetails(): Promise<void> {
    const current = thisOpening();
    let message: string;
    try {
      await api.copyDetails();
      message = "Copied.";
    } catch (reason) {
      message = `Couldn't copy (${api.errorMessage(reason)}); select the text above instead.`;
    }
    if (current()) {
      copied = message;
    }
  }

  /** A click on the dimmed area around the panel closes it. */
  function closeOnBackdrop(event: MouseEvent): void {
    if (event.target === dialog) {
      close();
    }
  }
</script>

<!-- Escape closes the dialog by itself (onclose); a click on the backdrop is extra. -->
<dialog
  class="about"
  bind:this={dialog}
  onclick={closeOnBackdrop}
  onclose={close}
  aria-labelledby="about-title"
>
  <div class="about-body">
    <header class="about-header">
      <img src={icon} alt="" width="64" height="64" />
      <div>
        <h2 id="about-title">frameprint</h2>
        <p class="tagline">A whole film in one image.</p>
        {#if info}
          <p class="about-version">
            Version {info.version}{#if info.commit}<span class="muted">
                &nbsp;· {info.commit}
              </span>{/if}
          </p>
        {/if}
      </div>
    </header>

    {#if info}
      <dl class="about-facts">
        <dt>Author</dt>
        <dd>
          {#each info.authors as author (author)}
            {@const { name, email } = splitAuthor(author)}
            <div>
              {name}{#if email}<span class="muted">&nbsp;· {email}</span>{/if}
            </div>
          {/each}
        </dd>
        <dt>Licence</dt>
        <dd>
          {info.licence}
          <button
            type="button"
            class="link after-text"
            onclick={() => (showLicence = !showLicence)}
          >
            {showLicence ? "Hide licence" : "View licence"}
          </button>
        </dd>
        <dt>Source code</dt>
        <dd>
          <button
            type="button"
            class="link"
            onclick={() => {
              openLink("repository");
            }}
          >
            {info.repository.replace(/^https:\/\//, "")}
          </button>
        </dd>
        <dt>System</dt>
        <dd>{info.system}</dd>
        <dt>Log</dt>
        <dd>
          {#if info.logFile}
            {info.logFile}
            <button
              type="button"
              class="link after-text"
              onclick={() => {
                act(api.showLog);
              }}
            >
              Show
            </button>
          {:else}
            <span class="muted">no folder for it on this system</span>
          {/if}
        </dd>
        <dt>Third party</dt>
        <dd>
          {#if info.licences}
            Licences of FFmpeg and the libraries frameprint is built with
            <button
              type="button"
              class="link after-text"
              onclick={() => {
                act(api.showLicences);
              }}
            >
              Show
            </button>
          {:else}
            <span class="muted">licences are included in installed builds</span>
          {/if}
        </dd>
      </dl>

      {#if showLicence}
        <pre class="about-licence">{info.licenceText}</pre>
      {/if}

      <section class="about-ffmpeg">
        <h3>FFmpeg</h3>
        {#if "Ok" in info.ffmpeg}
          {@const ffmpeg = info.ffmpeg.Ok}
          <p>
            Videos are read with FFmpeg {ffmpeg.version}
            ({ffmpeg.bundled ? "shipped with frameprint" : "installed on this computer"}). FFmpeg is
            a separate program by the FFmpeg developers, licensed under the
            {ffmpeg.licence}; frameprint runs it and does not change it.
          </p>
          <p class="muted about-path" title={ffmpeg.path}>{ffmpeg.path}</p>
          <p class="about-links">
            <button
              type="button"
              class="link"
              onclick={() => {
                openLink("ffmpegSource");
              }}
            >
              FFmpeg source code
            </button>
            <button
              type="button"
              class="link"
              onclick={() => {
                openLink("ffmpegLicence");
              }}
            >
              FFmpeg licence
            </button>
          </p>
        {:else}
          <p class="error">FFmpeg was not found: {info.ffmpeg.Err}</p>
        {/if}
      </section>

      <section class="about-report">
        <h3>Report a problem</h3>
        <p>
          Please include these details. They name no videos, and your home folder is written as ~.
        </p>
        <pre class="about-details">{info.details}</pre>
        <p class="about-links">
          <button
            type="button"
            onclick={() => {
              void copyDetails();
            }}
          >
            Copy details
          </button>
          <button
            type="button"
            onclick={() => {
              openLink("issues");
            }}
          >
            Open an issue
          </button>
          <span class="muted" role="status">{copied}</span>
        </p>
      </section>
    {:else if !error}
      <p class="muted">Loading…</p>
    {/if}

    {#if error}
      <p class="error">{error}</p>
    {/if}

    <footer class="about-footer">
      <button type="button" class="primary" onclick={close}>Close</button>
    </footer>
  </div>
</dialog>
