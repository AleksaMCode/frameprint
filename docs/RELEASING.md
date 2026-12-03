# Releasing frameprint
Releases are made by hand: the files are built and tested first, and only then tagged and uploaded. Nothing is published automatically.

## 1. Prepare
- [ ] Set the version in `Cargo.toml` (`[workspace.package] version`) and in `app/package.json`, then run `cargo update --workspace` and `npm --prefix app install` so both lock files follow. A test fails while the two versions differ.
- [ ] Regenerate the golden files, whose SVGs name the version: `FRAMEPRINT_UPDATE_GOLDEN=1 cargo test --package frameprint-cli --test cli`.
- [ ] Move the changes in `CHANGELOG.md` under the new version, with today's date in place of *Unreleased*.
- [ ] Merge into `main` and check that CI passes on every system.

## 2. Build the release files
Either way gives the same files: the installer, the AppImage and `.deb`, both command-line archives, and a `SHA256SUMS` for all of them.

- **On GitHub:** *Actions → Build release files → Run workflow*, on `main`. When it finishes, download the `frameprint-<version>` artifact from the run's page and unpack it into `release/<version>/`.
- **Locally:** run `cargo xtask package` on Windows, and on Ubuntu 22.04 for the Linux files. Put all the files in one `release/<version>/` folder and run `cargo xtask checksums release/<version>` to list them together.

## 3. Test them
On clean machines (virtual machines are fine). In each, open a short video, let the full render finish, save a PNG, an SVG and a JSON, and open About.

- [ ] **Windows 10:** run the installer (SmartScreen: *More info → Run anyway*), start frameprint from the Start menu, render and save, check that About's *Third party → Show* opens the licence files, then uninstall from *Settings → Apps*.
- [ ] **Windows 11:** the same.
- [ ] **Ubuntu 22.04:** `sudo apt install ./frameprint_<version>_amd64.deb`, start it from the applications menu, render and save, `sudo apt remove frameprint`. Then run the AppImage (`chmod +x`, and `sudo apt install libfuse2` if it doesn't start).
- [ ] **Ubuntu 26.04:** the same; the AppImage needs `libfuse2t64`.
- [ ] **Command line,** on Windows and on Linux: unpack the archive, run `frameprint-cli --version` (it should find the FFmpeg next to it) and render a video.
- [ ] **Checksums:** `sha256sum --check SHA256SUMS` in the release folder.

If something is wrong, fix it on `main` and build again from step 2. Nothing has been published yet, so the version stays the same.

## 4. Tag and publish
- [ ] Tag the commit the files were built from, and push the tag:

  ```sh
  git tag -a v1.0.0 -m "frameprint 1.0.0"
  git push origin v1.0.0
  ```
- [ ] On GitHub, *Releases → Draft a new release*, choose the tag, title it `frameprint 1.0.0`, paste the version's `CHANGELOG.md` section, and attach every file from `release/<version>/`, `SHA256SUMS` included.
- [ ] Publish it.

## FFmpeg source mirror
The FFmpeg licence asks for its exact source to be available where FFmpeg is shipped, and BtbN's builds may not stay online forever, so a frameprint release mirrors them. This is needed once per FFmpeg version, not once per frameprint release: before the first release, and again whenever `xtask/ffmpeg.toml` changes, before the frameprint release that ships the new FFmpeg.

- [ ] `cargo xtask ffmpeg-sources` downloads into `release/ffmpeg-<FFmpeg version>/`: the pinned builds (checksums checked), FFmpeg's source at that version, BtbN's build scripts (which name every library compiled in), a README and `SHA256SUMS`.
- [ ] Tag a commit `ffmpeg-<FFmpeg version>` (for example `ffmpeg-n9.1-7-gb19b76de55`), push the tag, and make a release from it with every file from that folder. Untick *Set as the latest release*, so the README's download link keeps pointing at frameprint itself. The licence files in each download link to this release's page.
