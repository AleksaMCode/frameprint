# Changelog
All notable changes to frameprint are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [1.0.0] - Unreleased
The first release.

### Added
- **Desktop app** for Windows 10 and 11 and for Linux (Ubuntu 22.04 and newer): open a video with *Open video…* or by dropping it on the window, change the settings in the sidebar, and save the barcode. The preview redraws as the settings change; only settings that change the colours read the film again.
- **Command-line tool** `frameprint-cli` with every option of the app, writing several files from one read of the film (`-o barcode.png -o barcode.svg`), with progress, `-q` to stay quiet and `-v`/`-vv`/`-vvv` to say what it is doing.
- **Two stripe colours:** *Average* blends every pixel of a slice of the film in linear light; *Dominant* sorts the colours into 3 to 8 clusters in Oklab and picks the one that stands out, with a *Vibrance* setting for how much saturated colours are favoured. Results are the same on every run and machine.
- **Twelve layouts:** strip, vertical strip, wheel (with an optional hole), rings outward or inward (of equal width or equal area), nested frames outward or inward, spiral (1 to 50 turns), grid (rows of a set length of time, read like text), skyline, waveform and sunburst.
- **Black bars** (letterboxing and pillarboxing) found and cropped automatically, or kept; on the command line also cropped to a given rectangle.
- **Start and end times** to leave out logos before a film or credits after it, as times from the start (`1:30`, `90s`, `2m`) or before the end (`-5m`).
- **Quick preview:** a rough barcode from keyframes within seconds, replaced by the full one when every frame has been read. It can be turned off in the app's *Advanced* section; on the command line `--quick` makes only the preview.
- **Sizes for screens and print:** HD, 4K, square, A3 and A2 at 300 DPI, or any custom size up to 32,768 pixels a side and 100 million pixels in all, with the number of stripes (1 to 100,000) set on its own.
- **PNG, SVG and JSON output:** images with the film's details in their metadata, vector files that scale without limit (sized in millimetres for print), and the stripe colours with their times as data.
- **About panel** with the version, the licence, the FFmpeg in use with links to its source and licence, the licences of the libraries frameprint is built with, the log file, and details to copy into a bug report. `frameprint-cli --version` prints the same details.
- **Log file** for the app (`%LOCALAPPDATA%\frameprint\logs` on Windows, `~/.local/share/frameprint/logs` on Linux), shown from the About panel and from a failed render or save.
- **FFmpeg included:** an LGPL build of FFmpeg comes with the app and the command-line tool, so nothing else needs installing.
- **Downloads:** a Windows installer, a Linux AppImage and `.deb`, and the command-line tool as a zip (Windows) or tar.gz (Linux), with a `SHA256SUMS` file to check them.

[1.0.0]: https://github.com/AleksaMCode/frameprint/releases/tag/v1.0.0
