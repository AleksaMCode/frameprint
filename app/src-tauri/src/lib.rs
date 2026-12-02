//! The frameprint desktop app: a window where a video becomes a movie
//! barcode. A quick keyframe preview appears first, then the full render
//! replaces it.
//!
//! The logic lives in [`Session`], which works without a window; the Tauri
//! commands here only move data between it and the window.

pub mod about;
pub mod protocol;
pub mod session;

use std::sync::Arc;

use tauri::ipc::Channel;
use tauri::{AppHandle, State};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_opener::OpenerExt;

pub use about::{AboutInfo, Link};
pub use protocol::{
    ProgressEvent, RenderError, RenderRequest, RenderResult, SaveRequest, SaveResult,
};
pub use session::{Session, describe, locate_tools};

/// Starts a render, stopping any older one, and returns its number for
/// [`render`].
///
/// Not `async` on purpose: Tauri runs plain commands as soon as they
/// arrive, like [`cancel`], but an `async` command's body only when the
/// runtime gets to it. Taking the number here keeps renders and cancels in
/// the order the window sent them.
#[tauri::command]
#[expect(
    clippy::needless_pass_by_value,
    reason = "Tauri hands state to commands by value"
)]
fn begin_render(session: State<'_, Arc<Session>>) -> u64 {
    session.begin()
}

/// Computes a barcode as render `job` (from [`begin_render`]); it stops
/// when a newer render begins or [`cancel`] is called, even before it
/// starts. Progress is sent on `on_progress`.
#[tauri::command]
async fn render(
    session: State<'_, Arc<Session>>,
    job: u64,
    request: RenderRequest,
    on_progress: Channel<ProgressEvent>,
) -> Result<RenderResult, RenderError> {
    let session = Arc::clone(&session);
    // Decoding takes seconds to minutes, so it runs off the async runtime.
    tauri::async_runtime::spawn_blocking(move || {
        let tools = locate_tools().map_err(RenderError::Failed)?;
        session.render(job, &tools, &request, &mut |progress| {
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

/// Saves the latest barcode; says what was saved.
#[tauri::command]
async fn save(
    session: State<'_, Arc<Session>>,
    request: SaveRequest,
) -> Result<SaveResult, String> {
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

/// What the About panel shows.
#[tauri::command]
async fn about() -> Result<AboutInfo, String> {
    // Finding FFmpeg runs it, so it stays off the async runtime.
    tauri::async_runtime::spawn_blocking(|| {
        let ffmpeg = about::find_ffmpeg();
        AboutInfo::new(ffmpeg.as_ref().map_err(String::as_str))
    })
    .await
    .map_err(|err| describe(&err))
}

/// Copies the About panel's details, for a bug report. Done here rather
/// than in the window, whose clipboard access depends on the web view.
#[tauri::command]
async fn copy_details(app: AppHandle) -> Result<(), String> {
    let info = tauri::async_runtime::spawn_blocking(|| {
        let ffmpeg = about::find_ffmpeg();
        AboutInfo::new(ffmpeg.as_ref().map_err(String::as_str))
    })
    .await
    .map_err(|err| describe(&err))?;
    app.clipboard()
        .write_text(info.details)
        .map_err(|err| describe(&err))
}

/// Opens one of the About panel's pages in the default browser.
#[tauri::command]
async fn open_link(app: AppHandle, link: Link) -> Result<(), String> {
    let url = tauri::async_runtime::spawn_blocking(move || link.url(about::find_ffmpeg))
        .await
        .map_err(|err| describe(&err))??;
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|err| describe(&err))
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
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .manage(Arc::new(Session::default()))
        .invoke_handler(tauri::generate_handler![
            begin_render,
            render,
            cancel,
            save,
            ffmpeg_path,
            about,
            copy_details,
            open_link
        ])
        .run(tauri::generate_context!())
}
