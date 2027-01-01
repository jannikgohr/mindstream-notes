//! The settings by name, for callers that write them as text. The schema is
//! the one the app draws its settings page from.

use std::sync::LazyLock;

use serde::Deserialize;
use serde_json::Value;

use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Setting {
    pub id: String,
    scope: String,
    #[serde(rename = "type")]
    kind: String,
    pub default: Option<Value>,
    #[serde(default)]
    pub options: Vec<Value>,
    min: Option<f64>,
    max: Option<f64>,
    #[serde(default)]
    browser_only: bool,
}

static SETTINGS: LazyLock<Vec<Setting>> = LazyLock::new(|| {
    let schema: Value = serde_json::from_str(include_str!("../../../src/lib/settings/schema.json"))
        .expect("bundled settings schema");
    let list = |value: &Value, key: &str| value[key].as_array().cloned().unwrap_or_default();
    list(&schema, "categories")
        .iter()
        .flat_map(|category| list(category, "sections"))
        .flat_map(|section| list(&section, "settings"))
        .map(|setting| serde_json::from_value(setting).expect("bundled setting"))
        // Buttons, notes and forms hold no value. Where the account is comes
        // from the session.
        .filter(|setting: &Setting| {
            setting.default.is_some() && !setting.browser_only && setting.id != "account.serverType"
        })
        .collect()
});

/// Every setting that holds a value.
pub fn all() -> &'static [Setting] {
    &SETTINGS
}

pub fn find(id: &str) -> AppResult<&'static Setting> {
    SETTINGS
        .iter()
        .find(|setting| setting.id == id)
        .ok_or_else(|| AppError::NotFound(format!("there is no setting {id}")))
}

impl Setting {
    /// Whether all vaults of the device share it.
    pub fn is_device_wide(&self) -> bool {
        self.scope == "D"
    }

    /// Read `text` as a value this setting takes.
    pub fn parse(&self, text: &str) -> AppResult<Value> {
        let refused = |takes: String| {
            Err(AppError::InvalidArg(format!(
                "{} takes {takes}, not {text:?}",
                self.id
            )))
        };
        let options = || {
            let names: Vec<_> = self.options.iter().filter_map(Value::as_str).collect();
            names.join(", ")
        };
        let text = text.trim();
        match self.kind.as_str() {
            "toggle" => match text {
                "true" | "on" => Ok(Value::Bool(true)),
                "false" | "off" => Ok(Value::Bool(false)),
                _ => refused("true or false".into()),
            },
            "slider" | "number" => {
                let min = self.min.unwrap_or(f64::MIN);
                let max = self.max.unwrap_or(f64::MAX);
                // A whole number stays one.
                match serde_json::from_str::<serde_json::Number>(text) {
                    Ok(number) if number.as_f64().is_some_and(|n| (min..=max).contains(&n)) => {
                        Ok(Value::Number(number))
                    }
                    _ => refused(format!("a number from {min} to {max}")),
                }
            }
            "select" | "radio" => match self.options.iter().find(|o| o.as_str() == Some(text)) {
                Some(option) => Ok(option.clone()),
                None => refused(format!("one of {}", options())),
            },
            "multi-select" => {
                let chosen: Vec<Value> = text
                    .split(',')
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(Value::from)
                    .collect();
                if chosen.iter().all(|name| self.options.contains(name)) {
                    Ok(Value::Array(chosen))
                } else {
                    refused(format!("a list of {}", options()))
                }
            }
            _ => Ok(Value::from(text)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn text_becomes_the_value_the_settings_page_would_store() {
        let parse = |id: &str, text: &str| find(id).unwrap().parse(text);
        assert_eq!(parse("account.syncEnabled", "off").unwrap(), json!(false));
        assert_eq!(parse("account.syncInterval", "5m").unwrap(), json!("5m"));
        assert_eq!(parse("editor.tabSize", "4").unwrap(), json!(4));
        assert_eq!(
            parse("language.spellcheck.languages", "en_US, fr").unwrap(),
            json!(["en_US", "fr"])
        );
        for (id, text) in [
            ("account.syncEnabled", "maybe"),
            ("account.syncInterval", "2m"),
            ("editor.tabSize", "40"),
            ("language.spellcheck.languages", "en_US, xx"),
        ] {
            assert!(parse(id, text).is_err(), "{id} {text}");
        }
        assert!(find("data.emptyTrash").is_err());
        assert!(find("account.serverType").is_err());
    }

    #[test]
    fn every_default_is_a_value_its_setting_takes() {
        for setting in all() {
            let default = setting.default.as_ref().unwrap();
            let text = match default {
                Value::String(text) => text.clone(),
                Value::Array(items) => {
                    let names: Vec<_> = items.iter().filter_map(Value::as_str).collect();
                    names.join(",")
                }
                other => other.to_string(),
            };
            assert_eq!(&setting.parse(&text).unwrap(), default, "{}", setting.id);
        }
    }
}
