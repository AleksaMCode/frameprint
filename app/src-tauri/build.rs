//! Generates Tauri's context (configuration, icons, permissions) and copies
//! the FFmpeg sidecars next to the executable.

fn main() {
    tauri_build::build();
}
