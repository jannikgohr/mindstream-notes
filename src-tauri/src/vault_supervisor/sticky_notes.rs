//! Small windows for text that is not meant to become a note. They belong to
//! the coordinator, so no vault saves, syncs, indexes or backs them up. The
//! text stays in the window's page; the coordinator only learns whether there
//! is any, to ask before it is lost. Converting one to a note is the only way
//! its text leaves, straight to a worker and never into the replay book.
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

use super::*;

pub(super) fn is_window(label: &str) -> bool {
    label.starts_with("sticky_")
}

pub(crate) fn open(app: &AppHandle) {
    if app.try_state::<Host>().is_none() {
        log::warn!("[sticky-notes] only the coordinator opens them");
        return;
    }
    let app = app.clone();
    // Building a webview inside a native event callback deadlocks on Windows.
    let _ = std::thread::Builder::new()
        .name("sticky-note".into())
        .spawn(move || {
            if let Err(error) = show(&app) {
                report_capture_failure(&app, &error.to_string());
            }
        });
}

fn show(app: &AppHandle) -> AppResult<()> {
    let label = format!("sticky_{}", Uuid::new_v4().simple());
    {
        let host = app.state::<Host>();
        let mut book = host.book.lock().map_err(|_| invalid())?;
        if book.quitting.is_some() {
            return Err(AppError::InvalidArg("the app is quitting".into()));
        }
        book.sticky_notes.insert(label.clone(), false);
    }
    let built = build(app, &label);
    if built.is_err() {
        forget(app, &label);
    }
    built
}

fn build(app: &AppHandle, label: &str) -> AppResult<()> {
    let (language, _) = picker_preferences(&crate::paths::app_data_root(app)?)?;
    let path = format!("sticky-note/?lang={}", urlencoding::encode(&language));
    let window = host_window(app, label, &path, |builder| {
        builder
            .title(crate::i18n::t_ui(&language, "stickyNote.title"))
            .inner_size(340.0, 260.0)
            .min_inner_size(220.0, 140.0)
            .decorations(false)
            .always_on_top(true)
    })?;
    let handle = app.clone();
    let label = label.to_owned();
    window.on_window_event(move |event| {
        if matches!(event, tauri::WindowEvent::Destroyed) {
            forget(&handle, &label);
        }
    });
    // The shortcut went to another process, so the window manager may leave the
    // keyboard there, and a paste would miss the note.
    crate::tray::focus_vault_window(app, &window);
    Ok(())
}

fn forget(app: &AppHandle, label: &str) {
    if let Ok(mut book) = app.state::<Host>().book.lock() {
        book.sticky_notes.remove(label);
    }
}

fn any_filled(app: &AppHandle) -> bool {
    app.state::<Host>()
        .book
        .lock()
        .is_ok_and(|book| book.sticky_notes.values().any(|filled| *filled))
}

/// Blocks on the answer, so never call it on the main thread.
pub(super) fn may_quit(app: &AppHandle) -> bool {
    !any_filled(app)
        || app
            .dialog()
            .message(native_text(app, "nativeDialog.stickyNotes.message"))
            .title("Mindstream Notes")
            .kind(MessageDialogKind::Warning)
            .buttons(MessageDialogButtons::OkCancelCustom(
                native_text(app, "nativeDialog.stickyNotes.quit"),
                native_text(app, "nativeDialog.stickyNotes.cancel"),
            ))
            .blocking_show()
}

/// Already translated: an update failure reaches the window as plain text.
fn refused(app: &AppHandle, key: &str) -> AppError {
    AppError::Refused {
        reason: "sticky_note",
        message: native_text(app, key),
    }
}

pub(crate) fn refuse_restart(app: &AppHandle) -> AppResult<()> {
    if any_filled(app) {
        return Err(refused(app, "nativeDialog.stickyNotes.update"));
    }
    Ok(())
}

#[tauri::command]
pub async fn open_sticky_note(app: AppHandle) -> CommandResult<()> {
    Ok(tauri::async_runtime::spawn_blocking(move || {
        let host = app
            .try_state::<Worker>()
            .ok_or_else(invalid)?
            .host
            .lock()
            .map_err(|_| invalid())?
            .clone();
        crate::foreground::transfer(&host);
        call(&host, &HostCommand::StickyNote).map(|_| ())
    })
    .await
    .map_err(|_| invalid())??)
}

#[tauri::command]
pub fn set_sticky_note_filled(
    app: AppHandle,
    window: WebviewWindow,
    filled: bool,
) -> CommandResult<()> {
    let host = app.try_state::<Host>().ok_or_else(invalid)?;
    let mut book = host.book.lock().map_err(|_| invalid())?;
    *book
        .sticky_notes
        .get_mut(window.label())
        .ok_or_else(invalid)? = filled;
    Ok(())
}

#[tauri::command]
pub async fn convert_sticky_note(app: AppHandle, text: String) -> CommandResult<()> {
    Ok(
        tauri::async_runtime::spawn_blocking(move || convert(&app, text))
            .await
            .map_err(|_| invalid())??,
    )
}

/// Saves the text as a note in the vault the tray would capture into.
fn convert(app: &AppHandle, text: String) -> AppResult<()> {
    let _job = {
        let host = app.try_state::<Host>().ok_or_else(invalid)?;
        let book = host.book.lock().map_err(|_| invalid())?;
        if !book.initialized || book.recovering || book.quitting.is_some() || book.handoff.is_some()
        {
            return Err(refused(app, "nativeDialog.stickyNotes.busy"));
        }
        host.jobs.enter()?
    };
    let (endpoint, launch_id) = ready_tray_destination(app)?;
    let request = request(&WorkerCommand::ConvertStickyNote { launch_id, text })?;
    // Leave room for the frame's own fields around the payload.
    if request.payload.to_string().len() > crate::coordinator_ipc::MAX_FRAME - 1024 {
        return Err(refused(app, "nativeDialog.stickyNotes.tooLong"));
    }
    crate::foreground::transfer(&endpoint);
    endpoint
        .retry_call(&request)?
        .map(|_| ())
        .map_err(AppError::InvalidArg)
}
