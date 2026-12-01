//! Exposes the target triple to the library as `FRAMEPRINT_TARGET`, so FFmpeg
//! sidecar file names (`ffmpeg-<triple>`) can be built at runtime.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let target = std::env::var("TARGET").unwrap_or_default();
    println!("cargo:rustc-env=FRAMEPRINT_TARGET={target}");
}
