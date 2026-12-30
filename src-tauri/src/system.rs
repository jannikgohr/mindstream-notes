//! How this copy was installed, and the newest release for copies the
//! updater plugin can't replace.
//!
//! The updater plugin replaces an AppImage, a Windows installer or a macOS
//! app. Our release manifest only lists those, so a .deb or .rpm install
//! would download the AppImage and fail to install it. Android has no
//! updater plugin at all.

use std::time::Duration;

use serde::Serialize;
use tauri::AppHandle;

use crate::error::CommandResult;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum InstallSource {
    Appimage,
    Deb,
    Rpm,
    Msi,
    Nsis,
    Macos,
    GooglePlay,
    Sideload,
    Unknown,
}

#[tauri::command]
pub fn install_source() -> CommandResult<InstallSource> {
    Ok(detect())
}

#[cfg(not(target_os = "android"))]
fn detect() -> InstallSource {
    use tauri::utils::config::BundleType;

    if std::env::var_os("APPIMAGE").is_some() {
        return InstallSource::Appimage;
    }
    // The bundler stamps the format into each binary it packages. A build
    // run straight from cargo has no stamp.
    match tauri::utils::platform::bundle_type() {
        Some(BundleType::AppImage) => InstallSource::Appimage,
        Some(BundleType::Deb) => InstallSource::Deb,
        Some(BundleType::Rpm) => InstallSource::Rpm,
        Some(BundleType::Msi) => InstallSource::Msi,
        Some(BundleType::Nsis) => InstallSource::Nsis,
        Some(BundleType::App | BundleType::Dmg) => InstallSource::Macos,
        None => InstallSource::Unknown,
    }
}

#[cfg(target_os = "android")]
fn detect() -> InstallSource {
    // The package manager calls a `tauri android dev` install a sideload too.
    if tauri::is_dev() {
        return InstallSource::Unknown;
    }
    match android::installer_package() {
        Ok(Some(installer)) if installer == "com.android.vending" => InstallSource::GooglePlay,
        Ok(_) => InstallSource::Sideload,
        Err(error) => {
            log::warn!("[system] installer lookup failed: {error}");
            InstallSource::Unknown
        }
    }
}

#[cfg(target_os = "android")]
mod android {
    use jni::objects::{JObject, JString, JValue};
    use jni::JavaVM;

    /// `PackageManager.getInstallerPackageName`, deprecated in API 30 but
    /// still answered, and the only form our minimum API 24 has.
    pub fn installer_package() -> Result<Option<String>, String> {
        let ctx = ndk_context::android_context();
        if ctx.vm().is_null() || ctx.context().is_null() {
            return Err("ndk_context is not initialised".into());
        }
        let vm = unsafe { JavaVM::from_raw(ctx.vm().cast()) }
            .map_err(|e| format!("JavaVM::from_raw: {e}"))?;
        let mut env = vm
            .attach_current_thread()
            .map_err(|e| format!("attach_current_thread: {e}"))?;
        let context = unsafe { JObject::from_raw(ctx.context().cast()) };

        let result = (|| {
            let manager = env
                .call_method(
                    &context,
                    "getPackageManager",
                    "()Landroid/content/pm/PackageManager;",
                    &[],
                )?
                .l()?;
            let name = env
                .call_method(&context, "getPackageName", "()Ljava/lang/String;", &[])?
                .l()?;
            let installer = env
                .call_method(
                    &manager,
                    "getInstallerPackageName",
                    "(Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(&name)],
                )?
                .l()?;
            if installer.is_null() {
                return Ok(None);
            }
            let installer: String = env.get_string(&JString::from(installer))?.into();
            Ok(Some(installer))
        })();
        result.map_err(|error: jni::errors::Error| {
            let _ = env.exception_clear();
            error.to_string()
        })
    }
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LatestRelease {
    pub version: String,
    pub last_breaking: Option<String>,
    pub upgrade_notes: Option<String>,
}

/// Read the updater manifest named in `plugins.updater.endpoints`.
#[tauri::command]
pub async fn latest_release(app: AppHandle) -> CommandResult<LatestRelease> {
    let endpoint = app
        .config()
        .plugins
        .0
        .get("updater")
        .and_then(|updater| updater.get("endpoints"))
        .and_then(|endpoints| endpoints.get(0))
        .and_then(serde_json::Value::as_str)
        .ok_or("no updater endpoint configured")?
        .to_owned();
    let manifest: serde_json::Value = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())?
        .get(endpoint)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    Ok(parse_manifest(&manifest).ok_or("the release manifest has no version")?)
}

fn parse_manifest(manifest: &serde_json::Value) -> Option<LatestRelease> {
    let text = |key: &str| {
        manifest
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    };
    Some(LatestRelease {
        // The release workflow writes the tag, `v1.2.3`.
        version: text("version")?.trim_start_matches('v').to_owned(),
        last_breaking: text("last_breaking"),
        upgrade_notes: text("upgrade_notes"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_version_drops_the_tag_prefix() {
        let manifest = serde_json::json!({
            "version": "v0.5.0",
            "last_breaking": "0.5.0",
            "upgrade_notes": "https://example.com/notes",
            "platforms": {}
        });
        assert_eq!(
            parse_manifest(&manifest),
            Some(LatestRelease {
                version: "0.5.0".into(),
                last_breaking: Some("0.5.0".into()),
                upgrade_notes: Some("https://example.com/notes".into()),
            })
        );
        assert_eq!(parse_manifest(&serde_json::json!({ "notes": "x" })), None);
    }
}
