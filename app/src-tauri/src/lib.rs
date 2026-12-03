//! The frameprint desktop app: a window where a video becomes a movie
//! barcode. A quick keyframe preview appears first, then the full render
//! replaces it.
//!
//! The logic lives in [`Session`], which works without a window; the Tauri
//! commands here only move data between it and the window.

pub mod about;
pub mod logging;
pub mod protocol;
pub mod session;

use std::path::PathBuf;
use std::sync::Arc;

use tauri::ipc::Channel;
use tauri::webview::PageLoadEvent;
use tauri::{AppHandle, Manager, State};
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
        let tools = locate_tools().map_err(|message| {
            log::error!("render {job} cannot start: {message}");
            RenderError::Failed(message)
        })?;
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
async fn about(app: AppHandle) -> Result<AboutInfo, String> {
    about_info(&app).await
}

/// What the About panel shows. Finding FFmpeg runs it, so it is done off
/// the async runtime.
async fn about_info(app: &AppHandle) -> Result<AboutInfo, String> {
    let log_file = log_file(app);
    let licences = licences_folder(app);
    tauri::async_runtime::spawn_blocking(move || {
        let ffmpeg = about::find_ffmpeg();
        AboutInfo::new(ffmpeg.as_ref().map_err(String::as_str), log_file.as_deref())
            .with_licences(licences.as_deref())
    })
    .await
    .map_err(|err| describe(&err))
}

/// The folder of licence files the installers put next to the app, if this
/// build has one (development builds do not).
fn licences_folder(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .resource_dir()
        .ok()
        .map(|dir| dir.join("licenses"))
        .filter(|dir| dir.is_dir())
}

/// Opens the folder of licence files in the file manager.
#[tauri::command]
async fn show_licences(app: AppHandle) -> Result<(), String> {
    let folder = licences_folder(&app)
        .ok_or_else(|| "this build has no licence files; installed builds do".to_owned())?;
    tauri::async_runtime::spawn_blocking(move || logging::show_folder(&folder))
        .await
        .map_err(|err| describe(&err))?
        .inspect_err(|message| log::warn!("could not show the licences: {message}"))
}

/// Copies the About panel's details, for a bug report. Done here rather
/// than in the window, whose clipboard access depends on the web view.
#[tauri::command]
async fn copy_details(app: AppHandle) -> Result<(), String> {
    let info = about_info(&app).await?;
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

/// The current log file, if the system has a folder for app logs.
fn log_file(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_log_dir().ok().map(|dir| logging::file(&dir))
}

/// Shows the log file in the file manager, or its folder while the file
/// does not exist yet.
#[tauri::command]
async fn show_log(app: AppHandle) -> Result<(), String> {
    let file = log_file(&app).ok_or_else(|| "there is no folder for the log file".to_owned())?;
    // Starting the file manager may wait on it, so it stays off the async runtime.
    tauri::async_runtime::spawn_blocking(move || logging::show(&file))
        .await
        .map_err(|err| describe(&err))?
        .inspect_err(|message| log::warn!("could not show the log: {message}"))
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
    logging::log_panics();
    tauri::Builder::default()
        // First, so the other plugins' start is logged too.
        .plugin(logging::plugin())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .manage(Arc::new(Session::default()))
        // The window starts hidden (tauri.conf.json) and shows once its page
        // has loaded: the splash is then its first sight, not a blank web
        // view, which is white until the page paints, also in dark mode.
        .on_page_load(|webview, payload| {
            if payload.event() == PageLoadEvent::Finished
                && let Err(err) = webview.window().show()
            {
                log::error!("the window could not be shown: {}", describe(&err));
            }
        })
        .setup(|app| {
            logging::log_start(log_file(app.handle()).as_deref());
            // Finding FFmpeg runs it; the window need not wait for that.
            std::thread::spawn(|| {
                let ffmpeg = about::find_ffmpeg();
                logging::log_ffmpeg(ffmpeg.as_ref().map_err(String::as_str));
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            begin_render,
            render,
            cancel,
            save,
            ffmpeg_path,
            about,
            copy_details,
            open_link,
            show_log,
            show_licences
        ])
        .run(tauri::generate_context!())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use tauri::utils::config::AppDirectoriesOverride;

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "tauri::generate_context! builds lookup tables with HashMap; nothing depends on their order"
    )]
    fn the_apps_folders_are_named_frameprint() {
        // Not the identifier (io.github.aleksamcode.frameprint), which Tauri
        // would otherwise name them after: the logs and the webview's data
        // go in one folder named like the app, e.g. %LOCALAPPDATA%\frameprint.
        let context: tauri::Context<tauri::Wry> = tauri::generate_context!();
        assert_eq!(
            context.config().app.app_directories_override,
            Some(AppDirectoriesOverride::Root(PathBuf::from(
                "$LOCALDATA/frameprint"
            )))
        );
    }
}
