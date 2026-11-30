//! Answers for the native file pickers in `e2e-data-dir` builds, which
//! WebDriver cannot click. Every other build gets a `take` that always
//! returns `None`, so the real dialog opens.

use tauri_plugin_dialog::FilePath;

/// `Some(None)` answers the next picker with a cancel.
#[cfg(feature = "e2e-data-dir")]
static NEXT: std::sync::Mutex<Option<Option<std::path::PathBuf>>> = std::sync::Mutex::new(None);

/// Answer the next file picker with `path`, or cancel it when `path` is
/// null. One answer serves one picker.
#[cfg(feature = "e2e-data-dir")]
#[tauri::command]
pub fn e2e_answer_next_picker(path: Option<String>) {
    *NEXT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(path.map(Into::into));
}

/// The answer a test queued for the next picker, consumed: `Some(None)` is a
/// cancel, `None` means nothing was queued and the dialog should open.
pub(crate) fn take() -> Option<Option<FilePath>> {
    #[cfg(feature = "e2e-data-dir")]
    return NEXT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
        .map(|answer| answer.map(FilePath::Path));
    #[cfg(not(feature = "e2e-data-dir"))]
    None
}
