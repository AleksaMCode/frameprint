# <img src="./resources/icon.svg" alt="frameprint logo" width="150" align="right"> frameprint


[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](https://opensource.org/licenses/MIT)
[![Rust 1.100.1](https://img.shields.io/badge/rust-1.100.1-B7410E.svg)](https://releases.rs/docs/1.100.1/)
[![Code style (Rust): rustfmt](https://img.shields.io/badge/code%20style%20-rustfmt-e3773e.svg)](https://rust-lang.github.io/rustfmt)
[![Code style (TS): Prettier](https://img.shields.io/badge/code%20style-prettier-ff69b4.svg)](https://github.com/prettier/prettier)
[![Node 26.13.0](https://img.shields.io/badge/node-26.13.0-3C873A.svg)](https://nodejs.org/en/blog/release/v26.13.0)
![](https://img.shields.io/github/v/release/AleksaMCode/frameprint)
[![CI](https://github.com/AleksaMCode/frameprint/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/AleksaMCode/frameprint/actions/workflows/ci.yml)
[![codecov](https://codecov.io/gh/AleksaMCode/frameprint/branch/main/graph/badge.svg)](https://codecov.io/gh/AleksaMCode/frameprint)

Turns a film into a *film barcode*: every slice of time becomes one coloured stripe, laid out as a single image.

**frameprint** is a desktop app and a command-line tool. Open a video, and it reads every frame, gives each slice of the film one colour, and lays those colours out as a strip, a wheel, rings, a spiral and more. The result shows a whole film at a glance: its palette, its rhythm, where it turns dark and where it opens up. Save it as a PNG or SVG to print or share, or as JSON to use the colours elsewhere.

<p align="center">
  <img src="./resources/frameprint.png" alt="The frameprint window: settings in a sidebar on the left, the barcode preview on the right" width="800">
</p>

## Table of contents
- [What it does](#what-it-does)
- [Examples](#examples)
  - [Average or dominant colour](#average-or-dominant-colour)
  - [Layouts](#layouts)
- [Install](#install)
- [Using the app](#using-the-app)
  - [Colours](#colours)
  - [Layout](#layout)
  - [Advanced](#advanced)
  - [Save](#save)
- [Command line](#command-line)
- [Licence](#licence)

## What it does
- **Two ways to colour a stripe.** *Average* blends every pixel of the stripe's frames, in linear light, so it is true to the overall tone of each moment. *Dominant* groups the colours into clusters and picks the one that stands out, favouring saturated colours, so it keeps the accents an average would wash out.
- **Twelve layouts.** Side by side or top to bottom, a wheel, rings (of equal width or equal area), nested frames, a spiral, a grid read like text, a skyline and a waveform whose heights follow how light each moment is, and a sunburst. See [Layouts](#layouts).
- **Black bars removed.** Letterboxing and pillarboxing are found and cropped automatically, so they don't darken every stripe. They can also be kept, or, on the command line, cropped by hand.
- **Any part of the film.** Start and end times skip the logos before a film or the credits after it.
- **A quick preview first.** A rough barcode from keyframes appears within seconds, then the full one replaces it when every frame has been read. Changing the layout or size only redraws; it never reads the film again.
- **Sizes for screens and print.** HD, 4K, square, A3 and A2 at 300 DPI, or any custom size up to 100 million pixels. The number of stripes can be set on its own.
- **PNG, SVG and JSON.** Sharp images at any size, a vector file that scales without limit, and the stripe colours with their times as data.
- **Everything included.** FFmpeg comes with the app, so it reads the common video formats with nothing else to install.

## Examples

### Average or dominant colour
*The Matrix* (1999) as a strip, coloured both ways. The average is softer and shows the film's overall green tint; the dominant colour is darker and more contrasted, picking out the deep greens and blacks the film is known for, with sharper lines where a single colour takes over.

<table>
  <tr>
    <th>Average</th>
    <th>Dominant</th>
  </tr>
  <tr>
    <td><img src="./resources/examples/the-matrix-average-strip.png" alt="The Matrix as a strip, average colours"></td>
    <td><img src="./resources/examples/the-matrix-dominant-strip.png" alt="The Matrix as a strip, dominant colours"></td>
  </tr>
</table>

### Layouts
*Inception* (2010), with dominant colours, in every layout. Each one shows the same film, from its first frame to its last; only the arrangement changes. Next to each name is how to get it on the command line: the value for `--layout`, plus any other option it needs.

<table>
  <tr>
    <th>Strip <code>strip</code></th>
    <th>Vertical strip <code>strip-vertical</code></th>
    <th>Grid <code>grid</code></th>
  </tr>
  <tr>
    <td align="center"><img src="./resources/examples/inception-dominant-strip.png" alt="Inception as a strip" width="280"></td>
    <td align="center"><img src="./resources/examples/inception-dominant-strip-vertical.png" alt="Inception as a vertical strip" width="88"></td>
    <td align="center"><img src="./resources/examples/inception-dominant-grid.png" alt="Inception as a grid" width="280"></td>
  </tr>
  <tr>
    <td>Side by side, from left to right.</td>
    <td>One above the other, from the top down, on an upright image.</td>
    <td>Rows of a fixed length of time, read like text.</td>
  </tr>
  <tr>
    <th>Skyline <code>skyline</code></th>
    <th>Waveform <code>waveform</code></th>
    <th>Sunburst <code>sunburst</code></th>
  </tr>
  <tr>
    <td align="center"><img src="./resources/examples/inception-dominant-skyline.png" alt="Inception as a skyline" width="280"></td>
    <td align="center"><img src="./resources/examples/inception-dominant-waveform.png" alt="Inception as a waveform" width="280"></td>
    <td align="center"><img src="./resources/examples/inception-dominant-sunburst.png" alt="Inception as a sunburst" width="280"></td>
  </tr>
  <tr>
    <td>Bars as tall as each moment is light, standing on the bottom.</td>
    <td>The same bars, mirrored about the middle.</td>
    <td>The bars bent around a circle, as rays.</td>
  </tr>
  <tr>
    <th>Wheel <code>wheel</code></th>
    <th>Wheel with a hole <code>wheel --hole 20</code></th>
    <th>Spiral, 5 turns <code>spiral</code></th>
  </tr>
  <tr>
    <td align="center"><img src="./resources/examples/inception-dominant-wheel-no-hole.png" alt="Inception as a wheel" width="280"></td>
    <td align="center"><img src="./resources/examples/inception-dominant-wheel.png" alt="Inception as a wheel with a hole in the middle" width="280"></td>
    <td align="center"><img src="./resources/examples/inception-dominant-spiral-5-turn.png" alt="Inception as a spiral of 5 turns" width="280"></td>
  </tr>
  <tr>
    <td>Slices of a circle, clockwise from 12 o'clock.</td>
    <td>The same, with a hole in the middle.</td>
    <td>Coiled from the middle outward.</td>
  </tr>
  <tr>
    <th>Rings, equal width <code>rings</code></th>
    <th>Rings, equal area <code>rings --ring-width area</code></th>
    <th>Rings, inward <code>rings-in</code></th>
  </tr>
  <tr>
    <td align="center"><img src="./resources/examples/inception-dominant-rings-out.png" alt="Inception as rings of equal width from the centre outward" width="280"></td>
    <td align="center"><img src="./resources/examples/inception-dominant-rings-out-equal-area.png" alt="Inception as rings of equal area from the centre outward" width="280"></td>
    <td align="center"><img src="./resources/examples/inception-dominant-rings-in.png" alt="Inception as rings from the edge inward" width="280"></td>
  </tr>
  <tr>
    <td>Rings like a tree's, all as wide, from the centre out.</td>
    <td>Every ring covers the same area, so each moment weighs the same.</td>
    <td>Rings from the edge in.</td>
  </tr>
  <tr>
    <th>Squares, outward <code>squares</code></th>
    <th>Squares, inward <code>squares-in</code></th>
    <th>Spiral, 20 turns <code>spiral --turns 20</code></th>
  </tr>
  <tr>
    <td align="center"><img src="./resources/examples/inception-dominant-square-out.png" alt="Inception as nested frames from the centre outward" width="280"></td>
    <td align="center"><img src="./resources/examples/inception-dominant-square-in.png" alt="Inception as nested frames from the edge inward" width="280"></td>
    <td align="center"><img src="./resources/examples/inception-dominant-spiral-20-turn.png" alt="Inception as a spiral of 20 turns" width="280"></td>
  </tr>
  <tr>
    <td>Nested frames in the image's shape, from the centre out.</td>
    <td>Nested frames from the edge in.</td>
    <td>More turns make a finer coil.</td>
  </tr>
</table>

## Install
<!-- Installers and downloads will be listed here. -->

## Using the app
Open a video with **Open video…** or drop it on the window. The barcode appears on the right and is redrawn as you change the settings in the sidebar. Settings that change the colours read the film again; the layout and the size only redraw it.

### Colours
| Setting | What it does |
|---|---|
| **Stripe colour** | *Average* (default) blends every pixel of each slice of the film; *Dominant* picks the colour that stands out. See [Average or dominant colour](#average-or-dominant-colour). |
| **Clusters** | With *Dominant*: how many groups the colours are sorted into before one is picked, 3 to 8 (default 5). More clusters find smaller accents. |
| **Vibrance** | With *Dominant*: how much saturated colours are favoured over large dull ones, 0 to 3 (default 1). At 0 the largest group always wins. |
| **Black bars** | *Crop automatically* (default) finds letterboxing and pillarboxing and leaves it out, so it doesn't darken every stripe; *Keep* uses the whole frame. |

### Layout
| Setting | What it does |
|---|---|
| **Shape** | How the stripes are arranged: one of the twelve [layouts](#layouts). |
| **Hole** | For the wheel and the sunburst: the size of the empty middle, 0 to 90% of the diameter (default 20%). |
| **Ring width** | For rings: *Equal* (default) makes every ring as wide, like a tree's, so the outer rings take up more of the image; *Equal area* makes every ring cover the same area, so each moment of the film weighs the same. |
| **Turns** | For the spiral: how many times it goes round, 1 to 20 (default 5). |
| **Row length** | For the grid: how much of the film each row holds, 1 to 15 minutes (default 5). |

### Advanced
Closed at first, as most films need none of these. If a value in it isn't valid, its field and the *Advanced* heading turn red, even while the section is closed, and nothing is rendered until it is fixed.

| Setting | What it does |
|---|---|
| **Stripes** | How many slices the film is cut into, each one stripe, 1 to 100,000 (default 1920). More stripes show shorter moments, up to about one per pixel of the saved image; beyond that they add no detail. |
| **Start** | Where to begin, to skip logos before the film: `1:30`, `90s`, `2m` or `90` (seconds). Empty starts at the beginning. |
| **End** | Where to stop: a time like `2:27:59`, or with a minus a time before the end, like `-5m` to leave out the last five minutes of credits. Empty runs to the end. |
| **Quick preview first** | Ticked (default): a rough barcode from keyframes appears within seconds, then the full one replaces it. Unticked: only the full barcode is made, a little sooner, with nothing shown until it is done. Changing it applies from the next render. |

### Save
| Setting | What it does |
|---|---|
| **Size** | The saved image's size: HD, 4K, A3 or A2 print at 300 DPI, or a square. With the vertical strip, landscape sizes are turned upright. |
| **Custom…** | Shows *Width* and *Height* fields, filled with the size chosen before. Each side can be 1 to 32,768 pixels, and the whole image at most 100 million pixels; a size outside that turns red and can't be saved. A custom size is used exactly as typed. |
| **PNG, SVG, JSON** | Save the barcode as an image, as a vector file that scales to any size, or as its stripe colours and times as data. Saving during the quick preview saves the preview, and says so. |


> [!NOTE]
> The **About frameprint** link at the bottom of the sidebar shows the version, the FFmpeg in use and where the log is, with details to copy into a bug report.

## Command line
Everything the app does is also available from the command line, for scripts and batches:

```
frameprint-cli film.mkv -o barcode.png
frameprint-cli film.mkv -o wheel.png -o wheel.svg --layout wheel --method dominant
frameprint-cli film.mkv -o poster.png --size a2 --start 1:30 --end -5m
```

The first writes an HD strip of average colours. The second writes a wheel of dominant colours as both PNG and SVG, from a single read of the film. The third makes an A2 print at 300 DPI, skipping the first minute and a half and the last five minutes. Run `frameprint-cli --help` for every option.

## Licence
frameprint is released under the [MIT licence](./LICENSE).

It uses [FFmpeg](https://ffmpeg.org), licensed under the LGPL, to read videos. The app ships an LGPL build of FFmpeg; its version, licence and source are listed in the app's About panel and in `frameprint-cli --version`.
