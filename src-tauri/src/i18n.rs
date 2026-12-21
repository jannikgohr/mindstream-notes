use std::{collections::HashMap, sync::LazyLock};

use serde::Deserialize;

include!(concat!(env!("OUT_DIR"), "/i18n_bundles.rs"));

const FALLBACK_LANGUAGE: &str = "en";

#[derive(Debug, Default, Deserialize)]
struct I18nBundle {
    #[serde(default)]
    ui: HashMap<String, String>,
}

static BUNDLES: LazyLock<HashMap<&'static str, I18nBundle>> = LazyLock::new(|| {
    let mut bundles = HashMap::new();
    for (code, raw) in I18N_BUNDLES {
        match serde_json::from_str::<I18nBundle>(raw) {
            Ok(bundle) => {
                bundles.insert(*code, bundle);
            }
            Err(err) => {
                log::warn!("[i18n] failed to parse {code}.json for Rust strings: {err}");
            }
        }
    }
    bundles
});

pub fn normalize_language_code(value: &str) -> &'static str {
    if let Some((code, _)) = BUNDLES.get_key_value(value) {
        return code;
    }
    FALLBACK_LANGUAGE
}

/// The `key:<variant>` forms that apply in the native app, most specific
/// first. The web side adds `browser` and `demo`, which never apply here.
fn variants() -> &'static [&'static str] {
    if cfg!(any(target_os = "android", target_os = "ios")) {
        &[std::env::consts::OS, "mobile"]
    } else {
        &[std::env::consts::OS]
    }
}

fn lookup<'a>(bundle: &'a I18nBundle, key: &str) -> Option<&'a String> {
    variants()
        .iter()
        .find_map(|variant| bundle.ui.get(&format!("{key}:{variant}")))
        .or_else(|| bundle.ui.get(key))
}

pub fn t_ui(language_code: &str, key: &str) -> String {
    let code = normalize_language_code(language_code);
    BUNDLES
        .get(code)
        .and_then(|bundle| lookup(bundle, key))
        .or_else(|| {
            BUNDLES
                .get(FALLBACK_LANGUAGE)
                .and_then(|bundle| lookup(bundle, key))
        })
        .cloned()
        .unwrap_or_else(|| key.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_variant_for_this_os_replaces_the_base_text() {
        let bundle = I18nBundle {
            ui: HashMap::from([
                ("greeting".to_string(), "base".to_string()),
                (
                    format!("greeting:{}", std::env::consts::OS),
                    "this os".to_string(),
                ),
                ("greeting:browser".to_string(), "browser".to_string()),
                ("other".to_string(), "plain".to_string()),
                ("other:browser".to_string(), "browser".to_string()),
            ]),
        };
        assert_eq!(lookup(&bundle, "greeting").unwrap(), "this os");
        assert_eq!(lookup(&bundle, "other").unwrap(), "plain");
    }
}
