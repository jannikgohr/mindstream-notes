//! Opens a link in the system browser on Android. The shell plugin's `open`
//! command runs a desktop launcher such as xdg-open, which Android lacks, so
//! it fails there. Its Rust API starts an Android intent instead.

use tauri::AppHandle;
use tauri_plugin_shell::ShellExt;

use crate::error::CommandResult;

#[tauri::command]
pub fn open_external_url(app: AppHandle, url: String) -> CommandResult<()> {
    let navigational = ["https:", "http:", "mailto:", "tel:"].iter().any(|scheme| {
        url.get(..scheme.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(scheme))
    });
    if !navigational {
        return Err("only web, mail and phone links open outside the app".into());
    }
    #[allow(deprecated)]
    app.shell()
        .open(url, None)
        .map_err(|error| error.to_string())?;
    Ok(())
}
