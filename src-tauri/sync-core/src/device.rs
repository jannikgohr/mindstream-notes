//! What this device calls itself to the server.

use std::sync::OnceLock;

const APP_NAME: &str = "Mindstream Notes";

static NAME: OnceLock<String> = OnceLock::new();

/// Name this device, where the system does not say enough: a browser has no
/// machine name to read, and only the page knows which browser it is.
pub fn set_name(name: String) {
    let _ = NAME.set(name);
}

/// The name this device goes by in the account's list of signed-in devices,
/// and in the title of a conflict copy it makes.
pub fn name() -> String {
    NAME.get().cloned().unwrap_or_else(from_system)
}

/// What this device calls itself to the server. It is the name the device
/// goes by in the account's list of signed-in devices, so it should let the
/// user tell their devices apart: the app, the machine's name where the
/// system gives one, and the system. No word of any language, because the
/// list shows it as it is to a user of any.
fn from_system() -> String {
    let machine = ["COMPUTERNAME", "HOSTNAME"]
        .iter()
        .find_map(|name| std::env::var(name).ok())
        .unwrap_or_default();
    describe_device(&machine, std::env::consts::OS)
}

fn describe_device(machine: &str, os: &str) -> String {
    let system = match os {
        "windows" => "Windows",
        "macos" => "macOS",
        "linux" => "Linux",
        "android" => "Android",
        "ios" => "iOS",
        other => other,
    };
    // The name travels in a header. Keep what a header can carry.
    let machine: String = machine
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ' '))
        .take(60)
        .collect();
    if machine.is_empty() {
        format!("{APP_NAME} ({system})")
    } else {
        format!("{APP_NAME} ({machine}, {system})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_is_named_by_app_machine_and_system() {
        assert_eq!(
            describe_device("DESKTOP-7QK2", "windows"),
            "Mindstream Notes (DESKTOP-7QK2, Windows)"
        );
        assert_eq!(
            describe_device("anns-macbook.local", "macos"),
            "Mindstream Notes (anns-macbook.local, macOS)"
        );
        // No machine name to be had, on a phone for one.
        assert_eq!(describe_device("", "android"), "Mindstream Notes (Android)");
        assert_eq!(
            describe_device("  ", "freebsd"),
            "Mindstream Notes (freebsd)"
        );
    }

    #[test]
    fn device_name_keeps_only_what_a_header_can_carry() {
        assert_eq!(
            describe_device("Büro\r\nX-Evil: 1", "linux"),
            "Mindstream Notes (BroX-Evil 1, Linux)"
        );
        let long = "a".repeat(500);
        assert_eq!(
            describe_device(&long, "linux"),
            format!("Mindstream Notes ({}, Linux)", "a".repeat(60))
        );
    }
}
