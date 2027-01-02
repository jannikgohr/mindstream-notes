use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AppEvent {
    ApiChanged,
    CaptureFailed,
    CustomWindowDecorationsChanged,
    DesktopSettingsChanged,
    EnvironmentQuitFailed,
    ImportProgress,
    IndexStale,
    InvitationsChanged,
    InviteLinkOpened,
    NativeMenuCommand,
    NoteDataChanged,
    OnboardingChanged,
    PluginJobsChanged,
    PluginsChanged,
    SessionEnded,
    ShowApp,
    SignaturesChanged,
    SyncCompleted,
    SyncFailed,
    SyncIncompatible,
    SyncRunning,
    SyncUnreachable,
    TrayNoteCreated,
    TreePulled,
    UiSettingsChanged,
    UpdateFailed,
}

impl AppEvent {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ApiChanged => "api-changed",
            Self::CaptureFailed => "capture-failed",
            Self::CustomWindowDecorationsChanged => "custom-window-decorations-changed",
            Self::DesktopSettingsChanged => "desktop-settings-changed",
            Self::EnvironmentQuitFailed => "environment-quit-failed",
            Self::ImportProgress => "import-progress",
            Self::IndexStale => "index-stale",
            Self::InvitationsChanged => "invitations-changed",
            Self::InviteLinkOpened => "invite-link-opened",
            Self::NativeMenuCommand => "native-menu-command",
            Self::NoteDataChanged => "note-data-changed",
            Self::OnboardingChanged => "onboarding-changed",
            Self::PluginJobsChanged => "plugin-jobs-changed",
            Self::PluginsChanged => "plugins-changed",
            Self::SessionEnded => "session-ended",
            Self::ShowApp => "show-app",
            Self::SignaturesChanged => "signatures-changed",
            Self::SyncCompleted => "sync-completed",
            Self::SyncFailed => "sync-failed",
            Self::SyncIncompatible => "sync-incompatible",
            Self::SyncRunning => "sync-running",
            Self::SyncUnreachable => "sync-unreachable",
            Self::TrayNoteCreated => "tray-note-created",
            Self::TreePulled => "tree-pulled",
            Self::UiSettingsChanged => "ui-settings-changed",
            Self::UpdateFailed => "update-failed",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::AppEvent;

    #[test]
    fn event_names_match_tauri_wire_names() {
        let cases = [
            (AppEvent::ApiChanged, "api-changed"),
            (AppEvent::CaptureFailed, "capture-failed"),
            (
                AppEvent::CustomWindowDecorationsChanged,
                "custom-window-decorations-changed",
            ),
            (AppEvent::EnvironmentQuitFailed, "environment-quit-failed"),
            (AppEvent::ImportProgress, "import-progress"),
            (AppEvent::IndexStale, "index-stale"),
            (AppEvent::PluginJobsChanged, "plugin-jobs-changed"),
            (AppEvent::DesktopSettingsChanged, "desktop-settings-changed"),
            (AppEvent::PluginsChanged, "plugins-changed"),
            (AppEvent::InvitationsChanged, "invitations-changed"),
            (AppEvent::InviteLinkOpened, "invite-link-opened"),
            (AppEvent::NativeMenuCommand, "native-menu-command"),
            (AppEvent::NoteDataChanged, "note-data-changed"),
            (AppEvent::SessionEnded, "session-ended"),
            (AppEvent::ShowApp, "show-app"),
            (AppEvent::SignaturesChanged, "signatures-changed"),
            (AppEvent::SyncCompleted, "sync-completed"),
            (AppEvent::SyncFailed, "sync-failed"),
            (AppEvent::SyncIncompatible, "sync-incompatible"),
            (AppEvent::SyncRunning, "sync-running"),
            (AppEvent::SyncUnreachable, "sync-unreachable"),
            (AppEvent::TrayNoteCreated, "tray-note-created"),
            (AppEvent::TreePulled, "tree-pulled"),
            (AppEvent::UiSettingsChanged, "ui-settings-changed"),
            (AppEvent::UpdateFailed, "update-failed"),
        ];

        for (event, expected) in cases {
            assert_eq!(event.as_str(), expected);
        }
    }
}
