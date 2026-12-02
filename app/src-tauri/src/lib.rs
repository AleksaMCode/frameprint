//! The frameprint desktop app: a window where a video becomes a movie
//! barcode. A quick keyframe preview appears first, then the full render
//! replaces it.
//!
//! The logic lives in [`Session`], which works without a window; the Tauri
//! commands here only move data between it and the window.

pub mod protocol;
pub mod session;

use std::sync::Arc;

use tauri::State;
use tauri::ipc::Channel;

pub use protocol::{ProgressEvent, RenderError, RenderRequest, RenderResult, SaveRequest};
pub use session::{Session, describe, locate_tools};

/// Computes a barcode, replacing any render in progress. Progress is sent
/// on `on_progress`.
#[tauri::command]
async fn render(
    session: State<'_, Arc<Session>>,
    request: RenderRequest,
    on_progress: Channel<ProgressEvent>,
) -> Result<RenderResult, RenderError> {
    let session = Arc::clone(&session);
    // Decoding takes seconds to minutes, so it runs off the async runtime.
    tauri::async_runtime::spawn_blocking(move || {
        let tools = locate_tools().map_err(RenderError::Failed)?;
        session.render(&tools, &request, &mut |progress| {
            // A closed window stops listening; the render ends anyway.
            let _ = on_progress.send(progress.into());
        })
    })
    .await
    .map_err(|err| RenderError::Failed(describe(&err)))?
}

/// Stops the render in progress, if any.
#[tauri::command]
#[expect(
    clippy::needless_pass_by_value,
    reason = "Tauri hands state to commands by value"
)]
fn cancel(session: State<'_, Arc<Session>>) {
    session.cancel();
}

/// Saves the latest barcode; returns the format's extension.
#[tauri::command]
async fn save(session: State<'_, Arc<Session>>, request: SaveRequest) -> Result<String, String> {
    let session = Arc::clone(&session);
    // Large print sizes take a moment to draw and compress.
    tauri::async_runtime::spawn_blocking(move || session.save(&request))
        .await
        .map_err(|err| describe(&err))?
}

/// Where `ffmpeg` is, or why it cannot be found.
#[tauri::command]
fn ffmpeg_path() -> Result<String, String> {
    locate_tools().map(|tools| tools.ffmpeg.display().to_string())
}

/// Opens the window and runs until it is closed.
///
/// # Errors
///
/// When Tauri cannot start.
#[expect(
    clippy::disallowed_types,
    reason = "tauri::generate_context! builds lookup tables with HashMap; nothing depends on their order"
)]
pub fn run() -> tauri::Result<()> {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Arc::new(Session::default()))
        .invoke_handler(tauri::generate_handler![render, cancel, save, ffmpeg_path])
        .run(tauri::generate_context!())
}
