//! A checking service the app talks to but does not know.
//!
//! This used to be a LanguageTool client. LanguageTool was then the only
//! service the app could speak to, its name was an entry in a host-owned
//! allow-list, and adding a second one meant editing this file and shipping a
//! release — which a third-party plugin cannot do. Now the plugin describes its
//! service as data and this executes that description.
//!
//! WHAT STAYS HOST-OWNED, and why the plugin only declares a SHAPE: a checker
//! sees the full text of every note the user types in. The host builds the
//! request, holds the connection and returns findings, so a plugin never
//! receives note text and cannot choose where it goes. Declaring the wire
//! format costs none of that.
//!
//! WHY THE REQUEST IS MADE HERE rather than by `fetch` in the WebView, which
//! the CSP would allow. A self-hosted server sends no CORS headers, so a
//! browser request to the common setup is refused before it is sent; Chromium's
//! Private Network Access rules gate page-to-LAN requests besides; and on the
//! platforms where the app is served from a custom scheme treated as secure, a
//! plain-`http://` server is blocked as mixed content. `reqwest` is subject to
//! none of the three. This is not a preference — it is the difference between
//! a self-hosted instance working and not.
//!
//! No `languagetool-rust` dependency: it pulls an entire second HTTP stack for
//! one POST, and we already have `reqwest`.
//!
//! NETWORK BOUNDARY: this is the only part of spellchecking that leaves the
//! machine. The dictionary path never touches the network at check time.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

use crate::error::{AppError, AppResult, CommandResult};

/// One finding, in the shape the frontend's diagnostics bus wants.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CheckerMatch {
    /// Offsets are relative to the submitted text.
    pub from: usize,
    pub to: usize,
    pub message: String,
    pub replacements: Vec<String>,
    /// The service's own rule category; the caller maps it to a kind.
    pub category: String,
}

/// How the request body carries its fields.
#[derive(Debug, Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Encoding {
    Form,
    Json,
}

/// Names the host's values take in the request. A field left out is not sent.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestFields {
    pub text: String,
    pub language: Option<String>,
    pub api_key: Option<String>,
    pub username: Option<String>,
    pub preferred_variants: Option<String>,
    pub disabled_categories: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestSpec {
    pub path: String,
    pub encoding: Encoding,
    pub fields: RequestFields,
    #[serde(default)]
    pub static_fields: BTreeMap<String, String>,
}

/// Where the findings live in the response, as JSON Pointers.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MatchSpec {
    pub list: String,
    pub offset: String,
    pub length: Option<String>,
    pub end: Option<String>,
    pub message: String,
    pub replacements: Option<String>,
    pub replacement_value: Option<String>,
    pub category: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectionSpec {
    pub code: String,
    /// Optional, and read by nothing: the language decision is made from the
    /// code alone. Declaring it is how a service that reports a score says so,
    /// which is what a future policy would need — but a service that reports
    /// none must not have to invent a pointer to be usable.
    #[serde(default)]
    pub confidence: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeSpec {
    pub path: String,
    pub list: String,
    pub language_code: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckerProtocol {
    pub trim_endpoint_suffix: Option<String>,
    pub check: RequestSpec,
    pub matches: MatchSpec,
    pub detection: Option<DetectionSpec>,
    pub probe: Option<ProbeSpec>,
}

/// Values the host supplies for a check; the protocol says where they go.
#[derive(Debug, Clone, Default)]
pub struct CheckInput<'a> {
    pub endpoint: &'a str,
    pub api_key: Option<&'a str>,
    pub username: Option<&'a str>,
    pub language: &'a str,
    pub text: &'a str,
    pub disabled_categories: &'a [String],
    pub preferred_variants: &'a [String],
}

/// The user's endpoint, with the declared suffix removed.
///
/// People paste whatever their server's documentation shows, which is often the
/// API root including its version segment — and a trailing slash comes along
/// for free. Both forms would otherwise build `/v2/v2/check`, which 404s and
/// reads as an unreachable server rather than a URL one segment too long.
fn base_url(endpoint: &str, trim_suffix: Option<&str>) -> String {
    let trimmed = endpoint.trim().trim_end_matches('/');
    match trim_suffix {
        Some(suffix) if !suffix.is_empty() => {
            trimmed.strip_suffix(suffix).unwrap_or(trimmed).to_string()
        }
        _ => trimmed.to_string(),
    }
}

/// A request to `path` under `base`, which is `endpoint` as the protocol
/// trims it. Requests carry note text and the API key, so the sync server's
/// rule holds: plain http only to this device or a private network, and no
/// redirects, which could send them on anywhere. What the plugin declares may
/// not lead away from the server the user entered either.
fn request(
    method: reqwest::Method,
    endpoint: &str,
    base: &str,
    path: &str,
) -> AppResult<reqwest::RequestBuilder> {
    use mindstream_sync_core::server::parse_server_url;
    let server = parse_server_url(endpoint.trim())?;
    let url = parse_server_url(&format!("{base}{path}"))?;
    if url.origin() != server.origin() {
        return Err(AppError::InvalidArg(format!(
            "checker path {path:?} leaves the server"
        )));
    }
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|err| AppError::InvalidArg(format!("checker client: {err}")))?;
    Ok(client.request(method, url))
}

/// The language value meaning "let the server decide".
const AUTO_LANGUAGE: &str = "auto";

/// How many replacements to keep per match.
///
/// A service can return dozens for one match. The popover shows six before
/// collapsing, so carrying more than a couple of screens' worth across IPC for
/// every finding in a document is waste.
const MAX_REPLACEMENTS: usize = 12;

/// Resolve a pointer, treating the empty pointer as the whole document.
fn at<'v>(value: &'v Value, pointer: &str) -> Option<&'v Value> {
    if pointer.is_empty() {
        Some(value)
    } else {
        value.pointer(pointer)
    }
}

fn string_at(value: &Value, pointer: &str) -> Option<String> {
    at(value, pointer)
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

fn usize_at(value: &Value, pointer: &str) -> Option<usize> {
    at(value, pointer)
        .and_then(|v| v.as_u64())
        .map(|n| n as usize)
}

/// Turn a response into findings, per the declared pointers.
///
/// A match missing its offset, extent or message is DROPPED rather than
/// defaulted. A finding placed at a guessed position underlines the wrong words,
/// which is worse than the finding never appearing — and silently wrong
/// squiggles are exactly what makes a checker feel broken.
fn into_matches(response: &Value, spec: &MatchSpec) -> Vec<CheckerMatch> {
    let Some(Value::Array(list)) = at(response, &spec.list) else {
        return Vec::new();
    };

    list.iter()
        .filter_map(|item| {
            let from = usize_at(item, &spec.offset)?;
            let to = match (&spec.length, &spec.end) {
                (Some(length), _) => from + usize_at(item, length)?,
                (None, Some(end)) => usize_at(item, end)?,
                (None, None) => return None,
            };
            if to <= from {
                return None;
            }
            Some(CheckerMatch {
                from,
                to,
                message: string_at(item, &spec.message)?,
                replacements: replacements_of(item, spec),
                category: spec
                    .category
                    .as_deref()
                    .and_then(|p| string_at(item, p))
                    .unwrap_or_default(),
            })
        })
        .collect()
}

/// Suggestions for one match — a list of strings, or of objects with the value
/// at a declared pointer inside each.
fn replacements_of(item: &Value, spec: &MatchSpec) -> Vec<String> {
    let Some(pointer) = spec.replacements.as_deref() else {
        return Vec::new();
    };
    let Some(Value::Array(list)) = at(item, pointer) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|entry| match spec.replacement_value.as_deref() {
            Some(inner) => string_at(entry, inner),
            None => entry.as_str().map(str::to_string),
        })
        .take(MAX_REPLACEMENTS)
        .collect()
}

/// Check one span of text against the service the protocol describes.
pub async fn check(
    input: CheckInput<'_>,
    protocol: &CheckerProtocol,
) -> AppResult<Vec<CheckerMatch>> {
    let first = check_once(&input, protocol, input.language, input.preferred_variants).await?;

    // Auto-detection is trusted when it lands on a language the user actually
    // writes, and only then. Otherwise re-ask, naming the language outright —
    // checking German prose against a French dictionary produces far more
    // nonsense than checking it against the wrong German variant.
    //
    // CONFIDENCE IS DELIBERATELY NOT CONSULTED, though the protocol still
    // declares where it lives. A floor of 0.5 used to sit alongside this test,
    // and measured against a real server it rejected nothing the test below
    // does not already reject: a short fragment scores 0.23–0.46 whether the
    // guess is right or wrong, so the floor threw away correct answers to
    // catch wrong ones the language list catches anyway. It cost a real bug —
    // a lone `Vertragsnummer` is detected as German at 0.462, was refused for
    // being under the floor, and got checked against whichever dictionary
    // happened to be first, which for a German-and-English user is a coin
    // flip. A wrong guess that names a language the user does not write is
    // still refused here, which is what the floor was actually protecting
    // against.
    if let Some(detection) = &protocol.detection {
        if input.language == AUTO_LANGUAGE && !input.preferred_variants.is_empty() {
            let code = string_at(&first, &detection.code).unwrap_or_default();
            let plausible = input
                .preferred_variants
                .iter()
                .any(|tag| same_language(tag, &code));
            if !plausible {
                let fallback = input.preferred_variants[0].clone();
                let retry = check_once(&input, protocol, &fallback, &[]).await?;
                return Ok(into_matches(&retry, &protocol.matches));
            }
        }
    }

    Ok(into_matches(&first, &protocol.matches))
}

/// True when two tags name the same language, ignoring the region.
///
/// `de-DE` and `de-AT` are the same language for this purpose: detection
/// picking the wrong variant is a minor issue, picking the wrong language is
/// not.
fn same_language(a: &str, b: &str) -> bool {
    let base = |tag: &str| tag.split('-').next().unwrap_or("").to_ascii_lowercase();
    !b.is_empty() && base(a) == base(b)
}

/// Assemble the declared fields for one request.
fn build_fields(
    input: &CheckInput<'_>,
    spec: &RequestSpec,
    language: &str,
    preferred_variants: &[String],
) -> Vec<(String, String)> {
    let fields = &spec.fields;
    let mut out: Vec<(String, String)> = vec![(fields.text.clone(), input.text.to_string())];

    if let Some(name) = &fields.language {
        out.push((name.clone(), language.to_string()));
    }
    if let Some(name) = &fields.disabled_categories {
        if !input.disabled_categories.is_empty() {
            out.push((name.clone(), input.disabled_categories.join(",")));
        }
    }
    // Only meaningful alongside automatic selection, and rejected otherwise by
    // at least one real service. Detection on a short paragraph is a coin toss
    // between regional variants, which barely matters for grammar but would
    // mis-spellcheck the whole paragraph — so the languages the user actually
    // selected are passed through to narrow the guess.
    if let Some(name) = &fields.preferred_variants {
        if language == AUTO_LANGUAGE && !preferred_variants.is_empty() {
            out.push((name.clone(), preferred_variants.join(",")));
        }
    }
    // Sent together: the services that want a key generally want an account
    // name with it, and a self-hosted instance usually needs neither.
    if let (Some(key), Some(user)) = (input.api_key, input.username) {
        if let Some(name) = &fields.api_key {
            out.push((name.clone(), key.to_string()));
        }
        if let Some(name) = &fields.username {
            out.push((name.clone(), user.to_string()));
        }
    }
    for (name, value) in &spec.static_fields {
        out.push((name.clone(), value.clone()));
    }
    out
}

async fn check_once(
    input: &CheckInput<'_>,
    protocol: &CheckerProtocol,
    language: &str,
    preferred_variants: &[String],
) -> AppResult<Value> {
    let base = base_url(input.endpoint, protocol.trim_endpoint_suffix.as_deref());
    let fields = build_fields(input, &protocol.check, language, preferred_variants);

    let request = request(
        reqwest::Method::POST,
        input.endpoint,
        &base,
        &protocol.check.path,
    )?;
    let request = match protocol.check.encoding {
        Encoding::Form => request.form(&fields),
        Encoding::Json => {
            let body: serde_json::Map<String, Value> = fields
                .into_iter()
                .map(|(k, v)| (k, Value::String(v)))
                .collect();
            request.json(&Value::Object(body))
        }
    };

    let response = request
        .send()
        .await
        .map_err(|err| AppError::InvalidArg(format!("checker request failed: {err}")))?;

    let status = response.status();
    if !status.is_success() {
        return Err(AppError::InvalidArg(format!("checker returned {status}")));
    }

    response
        .json()
        .await
        .map_err(|err| AppError::InvalidArg(format!("checker response invalid: {err}")))
}

/// Outcome of a connection test, ready to show the user.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestConnectionResult {
    pub ok: bool,
    /// Server-provided detail — a language count on success, the failure reason
    /// otherwise. Not translated: it reports what the server said.
    pub detail: String,
    /// Selected languages this server does NOT offer, as BCP-47 tags.
    ///
    /// The most useful thing a connection test can report for a self-hosted
    /// instance: a container can be perfectly reachable and simply not have the
    /// language you write in, which otherwise shows up as "grammar checking
    /// does nothing" with no explanation.
    pub missing_languages: Vec<String>,
}

/// Text used to verify credentials.
///
/// A FIXED sample, never note content: a connection test must not be a way to
/// send the user's writing somewhere before they have decided the server is one
/// they trust.
///
/// Deliberately meaningless rather than a sentence with a planted mistake. An
/// earlier version relied on a wrong sentence coming back with matches, which
/// assumed rules a self-hosted server may simply not have — n-gram data is a
/// multi-gigabyte optional download, and many instances ship with one language
/// or none. All this needs to establish is that the server ACCEPTS an
/// authenticated request.
const PROBE_TEXT: &str = "test";

/// Check that a service is reachable and, when credentials are supplied, that
/// they work.
///
/// Reachability goes through the declared probe path rather than the check
/// path: it is a plain GET that needs no auth and carries no text at all, so
/// the common case of "is my container up?" sends nothing anywhere. A protocol
/// without a probe can still be tested — it just costs the fixed sample above.
pub async fn test_connection(
    endpoint: &str,
    api_key: Option<&str>,
    username: Option<&str>,
    wanted_languages: &[String],
    protocol: &CheckerProtocol,
) -> TestConnectionResult {
    let base = base_url(endpoint, protocol.trim_endpoint_suffix.as_deref());

    let Some(probe) = &protocol.probe else {
        return probe_with_check(endpoint, api_key, username, protocol).await;
    };
    let probe_request = match request(reqwest::Method::GET, endpoint, &base, &probe.path) {
        Ok(request) => request,
        Err(err) => {
            return TestConnectionResult {
                ok: false,
                detail: format!("{err}"),
                missing_languages: Vec::new(),
            }
        }
    };

    let offered: Vec<String> = match probe_request.send().await {
        Ok(response) if response.status().is_success() => match response.json::<Value>().await {
            Ok(body) => language_codes(&body, probe),
            Err(err) => {
                return TestConnectionResult {
                    ok: false,
                    // Reached something, but not the service — usually a proxy
                    // or the wrong port.
                    detail: format!("not the expected server: {err}"),
                    missing_languages: Vec::new(),
                };
            }
        },
        Ok(response) => {
            return TestConnectionResult {
                ok: false,
                detail: format!("server returned {}", response.status()),
                missing_languages: Vec::new(),
            }
        }
        Err(err) => {
            return TestConnectionResult {
                ok: false,
                detail: format!("{err}"),
                missing_languages: Vec::new(),
            }
        }
    };

    let missing: Vec<String> = wanted_languages
        .iter()
        .filter(|wanted| !offered.iter().any(|have| same_language(wanted, have)))
        .cloned()
        .collect();

    // Only worth a second request when there are credentials to verify; a
    // self-hosted server usually has none.
    if api_key.is_some() && username.is_some() {
        // Probe in a language the server actually offers, so a German-only
        // instance is not failed for lacking English.
        let probe_language = wanted_languages
            .iter()
            .find(|wanted| offered.iter().any(|have| same_language(wanted, have)))
            .cloned()
            .or_else(|| offered.first().cloned())
            .unwrap_or_else(|| "en-US".to_string());

        let input = CheckInput {
            endpoint,
            api_key,
            username,
            language: &probe_language,
            text: PROBE_TEXT,
            disabled_categories: &[],
            preferred_variants: &[],
        };
        if let Err(err) = check_once(&input, protocol, &probe_language, &[]).await {
            return TestConnectionResult {
                ok: false,
                detail: format!("{err}"),
                missing_languages: missing,
            };
        }
    }

    TestConnectionResult {
        ok: true,
        detail: format!("{} languages available", offered.len()),
        missing_languages: missing,
    }
}

/// Fallback reachability test for a protocol that declares no probe path.
async fn probe_with_check(
    endpoint: &str,
    api_key: Option<&str>,
    username: Option<&str>,
    protocol: &CheckerProtocol,
) -> TestConnectionResult {
    let input = CheckInput {
        endpoint,
        api_key,
        username,
        language: AUTO_LANGUAGE,
        text: PROBE_TEXT,
        disabled_categories: &[],
        preferred_variants: &[],
    };
    match check_once(&input, protocol, AUTO_LANGUAGE, &[]).await {
        Ok(_) => TestConnectionResult {
            ok: true,
            detail: "server reachable".to_string(),
            missing_languages: Vec::new(),
        },
        Err(err) => TestConnectionResult {
            ok: false,
            detail: format!("{err}"),
            missing_languages: Vec::new(),
        },
    }
}

/// BCP-47 tags a probe response offers, trying each declared pointer in turn.
fn language_codes(body: &Value, probe: &ProbeSpec) -> Vec<String> {
    let Some(Value::Array(list)) = at(body, &probe.list) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|entry| {
            probe
                .language_code
                .iter()
                .find_map(|pointer| string_at(entry, pointer))
        })
        .collect()
}

/// The plugin's secret setting that holds the key. The page only knows one is
/// set, so the backend reads it here.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeySetting {
    plugin_id: String,
    setting: String,
}

fn read_key(app: &tauri::AppHandle, key: Option<KeySetting>) -> AppResult<Option<String>> {
    let Some(key) = key else { return Ok(None) };
    crate::plugins::settings::secret(
        &crate::paths::app_data_root(app)?,
        crate::plugins::settings::secrets_key(app).as_ref(),
        &key.plugin_id,
        &key.setting,
    )
}

#[tauri::command]
pub async fn text_checker_test_connection(
    app: tauri::AppHandle,
    endpoint: String,
    api_key: Option<KeySetting>,
    username: Option<String>,
    wanted_languages: Vec<String>,
    protocol: CheckerProtocol,
) -> CommandResult<TestConnectionResult> {
    let api_key = read_key(&app, api_key)?;
    Ok(test_connection_command(endpoint, api_key, username, wanted_languages, protocol).await)
}

async fn test_connection_command(
    endpoint: String,
    api_key: Option<String>,
    username: Option<String>,
    wanted_languages: Vec<String>,
    protocol: CheckerProtocol,
) -> TestConnectionResult {
    test_connection(
        &endpoint,
        api_key.as_deref(),
        username.as_deref(),
        &wanted_languages,
        &protocol,
    )
    .await
}

// Tauri injects each call argument individually, so the arg count is the
// command's payload shape rather than something to refactor away.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn text_checker_check(
    app: tauri::AppHandle,
    endpoint: String,
    api_key: Option<KeySetting>,
    username: Option<String>,
    language: String,
    text: String,
    disabled_categories: Vec<String>,
    preferred_variants: Vec<String>,
    protocol: CheckerProtocol,
) -> CommandResult<Vec<CheckerMatch>> {
    let api_key = read_key(&app, api_key)?;
    Ok(check_command(
        endpoint,
        api_key,
        username,
        language,
        text,
        disabled_categories,
        preferred_variants,
        protocol,
    )
    .await?)
}

#[allow(clippy::too_many_arguments)]
async fn check_command(
    endpoint: String,
    api_key: Option<String>,
    username: Option<String>,
    language: String,
    text: String,
    disabled_categories: Vec<String>,
    preferred_variants: Vec<String>,
    protocol: CheckerProtocol,
) -> AppResult<Vec<CheckerMatch>> {
    check(
        CheckInput {
            endpoint: &endpoint,
            api_key: api_key.as_deref(),
            username: username.as_deref(),
            language: &language,
            text: &text,
            disabled_categories: &disabled_categories,
            preferred_variants: &preferred_variants,
        },
        &protocol,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The LanguageTool protocol, exactly as its manifest declares it.
    ///
    /// Loaded as JSON rather than built with struct literals on purpose: these
    /// tests then prove the declaration a real plugin ships actually drives the
    /// generic client, which is the whole claim of this module.
    fn languagetool() -> CheckerProtocol {
        serde_json::from_str(LANGUAGETOOL_JSON).unwrap()
    }

    const LANGUAGETOOL_JSON: &str = r#"{
              "trimEndpointSuffix": "/v2",
              "check": {
                "path": "/v2/check",
                "encoding": "form",
                "fields": {
                  "text": "text",
                  "language": "language",
                  "apiKey": "apiKey",
                  "username": "username",
                  "preferredVariants": "preferredVariants",
                  "disabledCategories": "disabledCategories"
                }
              },
              "matches": {
                "list": "/matches",
                "offset": "/offset",
                "length": "/length",
                "message": "/message",
                "replacements": "/replacements",
                "replacementValue": "/value",
                "category": "/rule/category/id"
              },
              "detection": {
                "code": "/language/detectedLanguage/code",
                "confidence": "/language/detectedLanguage/confidence"
              },
              "probe": {
                "path": "/v2/languages",
                "list": "",
                "languageCode": ["/longCode", "/code"]
              }
            }"#;

    #[test]
    fn the_fixture_is_the_protocol_the_plugin_actually_ships() {
        // "Exactly as its manifest declares it" was a comment, and a comment
        // cannot notice the manifest changing. Every test in this module is
        // only evidence about the real plugin while these two agree.
        let manifest: Value =
            serde_json::from_str(include_str!("../../../plugins/languagetool/manifest.json"))
                .unwrap();
        let shipped = &manifest["contributes"]["textCheckers"][0]["protocol"];

        assert_eq!(
            serde_json::from_str::<Value>(LANGUAGETOOL_JSON).unwrap(),
            *shipped
        );
    }

    fn parse(json: &str) -> Vec<CheckerMatch> {
        let value: Value = serde_json::from_str(json).unwrap();
        into_matches(&value, &languagetool().matches)
    }

    /// A real `/v2/check` response, trimmed to the fields we read.
    fn sample() -> &'static str {
        r#"{"matches":[
            {"message":"Possible spelling mistake found.","offset":4,"length":5,
             "replacements":[{"value":"tests"},{"value":"text"}],
             "rule":{"id":"MORFOLOGIK_RULE","category":{"id":"TYPOS"}}},
            {"message":"Use a comma here.","offset":20,"length":1,
             "replacements":[],
             "rule":{"id":"COMMA_RULE","category":{"id":"PUNCTUATION"}}}
          ]}"#
    }

    #[test]
    fn both_declared_detection_pointers_resolve() {
        // Measured shapes: a full sentence scores 0.99, a single word 0.43 —
        // and at 0.43 the server called the German "Sterbeurkunde" French.
        // Only the code decides anything now, so "fr" is refused for naming a
        // language the user does not write rather than for the score beside
        // it. The confidence pointer is asserted because the manifest still
        // declares one, and a declared pointer that resolves to nothing is a
        // manifest saying something untrue about the service.
        let json: Value = serde_json::from_str(
            r#"{"matches":[],"language":{"detectedLanguage":{"code":"fr","confidence":0.429}}}"#,
        )
        .unwrap();
        let detection = languagetool().detection.unwrap();
        assert_eq!(string_at(&json, &detection.code).unwrap(), "fr");
        let confidence = detection.confidence.expect("the fixture declares one");
        assert_eq!(at(&json, &confidence).and_then(|v| v.as_f64()), Some(0.429));
    }

    #[test]
    fn a_service_that_reports_no_confidence_still_declares_detection() {
        // The pointer is optional precisely so this parses. Before it was, a
        // checker whose service reports only a code could not declare
        // detection at all, and lost the language decision with it.
        let mut without: Value = serde_json::from_str(LANGUAGETOOL_JSON).unwrap();
        without["detection"]
            .as_object_mut()
            .unwrap()
            .remove("confidence");

        let protocol: CheckerProtocol = serde_json::from_value(without).unwrap();
        let detection = protocol.detection.expect("code alone is a detection spec");
        assert_eq!(detection.code, "/language/detectedLanguage/code");
        assert_eq!(detection.confidence, None);
    }

    #[test]
    fn tolerates_a_response_without_language_information() {
        let json: Value = serde_json::from_str(r#"{"matches":[]}"#).unwrap();
        let detection = languagetool().detection.unwrap();
        assert_eq!(string_at(&json, &detection.code), None);
    }

    #[test]
    fn treats_regional_variants_as_the_same_language() {
        // Detection picking de-AT for de-DE prose is a non-issue; picking
        // French is the failure this guards.
        assert!(same_language("de-DE", "de-AT"));
        assert!(same_language("de-DE", "de"));
        assert!(same_language("en-US", "en-GB"));
        assert!(!same_language("de-DE", "fr"));
        assert!(!same_language("de-DE", ""));
    }

    #[test]
    fn accepts_the_url_forms_people_actually_paste() {
        // A LanguageTool server's own docs show the API root, so `/v2` and a
        // trailing slash are what users copy. Both used to produce
        // `/v2/v2/check`, which 404s and reads as "server unreachable".
        for input in [
            "http://192.168.178.130:8081",
            "http://192.168.178.130:8081/",
            "http://192.168.178.130:8081/v2",
            "http://192.168.178.130:8081/v2/",
            "  http://192.168.178.130:8081/v2/  ",
        ] {
            assert_eq!(
                base_url(input, Some("/v2")),
                "http://192.168.178.130:8081",
                "{input}"
            );
        }
    }

    #[test]
    fn leaves_a_path_prefix_alone() {
        // A server behind a reverse proxy at /languagetool must keep it.
        assert_eq!(
            base_url("https://example.com/languagetool/v2/", Some("/v2")),
            "https://example.com/languagetool"
        );
    }

    #[test]
    fn trims_nothing_when_the_protocol_declares_no_suffix() {
        assert_eq!(
            base_url("https://example.com/api/", None),
            "https://example.com/api"
        );
    }

    #[test]
    fn converts_offset_and_length_into_a_range() {
        // The service reports offset + length; the diagnostics model is a
        // half-open range, and confusing the two shifts every squiggle.
        let out = parse(sample());
        assert_eq!((out[0].from, out[0].to), (4, 9));
        assert_eq!((out[1].from, out[1].to), (20, 21));
    }

    #[test]
    fn reads_an_end_offset_when_the_protocol_declares_one() {
        // The other half of the extent rule: a service that reports where a
        // finding ends rather than how long it is.
        let spec: MatchSpec = serde_json::from_str(
            r#"{"list":"/m","offset":"/start","end":"/stop","message":"/msg"}"#,
        )
        .unwrap();
        let body: Value =
            serde_json::from_str(r#"{"m":[{"start":3,"stop":8,"msg":"x"}]}"#).unwrap();
        let out = into_matches(&body, &spec);
        assert_eq!((out[0].from, out[0].to), (3, 8));
    }

    #[test]
    fn reads_replacements_given_as_plain_strings() {
        // No replacementValue pointer: the entries are the strings themselves.
        let spec: MatchSpec = serde_json::from_str(
            r#"{"list":"/m","offset":"/o","length":"/l","message":"/msg","replacements":"/fix"}"#,
        )
        .unwrap();
        let body: Value =
            serde_json::from_str(r#"{"m":[{"o":0,"l":2,"msg":"x","fix":["aa","bb"]}]}"#).unwrap();
        assert_eq!(into_matches(&body, &spec)[0].replacements, vec!["aa", "bb"]);
    }

    #[test]
    fn flattens_replacements_in_order() {
        assert_eq!(parse(sample())[0].replacements, vec!["tests", "text"]);
    }

    #[test]
    fn keeps_the_category_so_the_caller_can_map_a_kind() {
        let out = parse(sample());
        assert_eq!(out[0].category, "TYPOS");
        assert_eq!(out[1].category, "PUNCTUATION");
    }

    #[test]
    fn tolerates_a_match_with_no_replacements() {
        assert!(parse(sample())[1].replacements.is_empty());
    }

    #[test]
    fn tolerates_a_rule_without_a_category() {
        let json = r#"{"matches":[{"message":"m","offset":0,"length":1,"rule":{"id":"X"}}]}"#;
        assert_eq!(parse(json)[0].category, "");
    }

    #[test]
    fn tolerates_an_empty_result() {
        assert!(parse(r#"{"matches":[]}"#).is_empty());
    }

    #[test]
    fn tolerates_a_response_that_is_not_the_expected_shape() {
        // A proxy or the wrong port answers with something else entirely. No
        // findings is the right answer; panicking on the editor's hot path is
        // not.
        assert!(parse(r#"{"error":"nope"}"#).is_empty());
    }

    #[test]
    fn drops_a_match_that_cannot_be_placed() {
        // A finding with no offset would otherwise be defaulted to position 0
        // and underline the wrong words — worse than not showing it at all.
        let json = r#"{"matches":[{"message":"m","length":1,"rule":{"id":"X"}},
                       {"message":"m2","offset":2,"length":1,"rule":{"id":"X"}}]}"#;
        let out = parse(json);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].message, "m2");
    }

    #[test]
    fn drops_an_empty_range() {
        let json = r#"{"matches":[{"message":"m","offset":5,"length":0,"rule":{"id":"X"}}]}"#;
        assert!(parse(json).is_empty());
    }

    #[test]
    fn caps_replacements() {
        let many: Vec<String> = (0..40).map(|i| format!(r#"{{"value":"{i}"}}"#)).collect();
        let json = format!(
            r#"{{"matches":[{{"message":"m","offset":0,"length":1,"replacements":[{}],"rule":{{"id":"X"}}}}]}}"#,
            many.join(",")
        );
        assert_eq!(parse(&json)[0].replacements.len(), MAX_REPLACEMENTS);
    }

    #[test]
    fn reads_probe_languages_through_either_pointer() {
        let protocol = languagetool();
        let probe = protocol.probe.unwrap();
        let body: Value = serde_json::from_str(
            r#"[{"name":"German","code":"de","longCode":"de-DE"},{"name":"X","code":"xx"}]"#,
        )
        .unwrap();
        // longCode wins where present; code is the fallback.
        assert_eq!(language_codes(&body, &probe), vec!["de-DE", "xx"]);
    }

    #[test]
    fn builds_the_declared_request_fields() {
        let protocol = languagetool();
        let variants = vec!["de-DE".to_string(), "en-US".to_string()];
        let disabled = vec!["TYPOS".to_string()];
        let input = CheckInput {
            endpoint: "http://x",
            api_key: Some("k"),
            username: Some("u"),
            language: AUTO_LANGUAGE,
            text: "hello",
            disabled_categories: &disabled,
            preferred_variants: &variants,
        };
        let fields = build_fields(&input, &protocol.check, AUTO_LANGUAGE, &variants);
        let get = |name: &str| {
            fields
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
        };
        assert_eq!(get("text").as_deref(), Some("hello"));
        assert_eq!(get("language").as_deref(), Some("auto"));
        assert_eq!(get("disabledCategories").as_deref(), Some("TYPOS"));
        assert_eq!(get("preferredVariants").as_deref(), Some("de-DE,en-US"));
        assert_eq!(get("apiKey").as_deref(), Some("k"));
        assert_eq!(get("username").as_deref(), Some("u"));
    }

    #[test]
    fn omits_preferred_variants_when_a_language_is_named() {
        // Real servers reject the combination, so this is not merely tidy.
        let protocol = languagetool();
        let variants = vec!["de-DE".to_string()];
        let input = CheckInput {
            endpoint: "http://x",
            language: "de-DE",
            text: "hello",
            preferred_variants: &variants,
            ..Default::default()
        };
        let fields = build_fields(&input, &protocol.check, "de-DE", &variants);
        assert!(!fields.iter().any(|(k, _)| k == "preferredVariants"));
    }

    #[test]
    fn omits_credentials_unless_both_are_present() {
        // Self-hosted instances usually have neither, and sending half a
        // credential pair is rejected rather than ignored.
        let protocol = languagetool();
        let input = CheckInput {
            endpoint: "http://x",
            api_key: Some("k"),
            username: None,
            language: "de-DE",
            text: "hello",
            ..Default::default()
        };
        let fields = build_fields(&input, &protocol.check, "de-DE", &[]);
        assert!(!fields.iter().any(|(k, _)| k == "apiKey"));
    }

    #[test]
    fn sends_static_fields_verbatim() {
        let spec: RequestSpec = serde_json::from_str(
            r#"{"path":"/c","encoding":"json","fields":{"text":"t"},
                "staticFields":{"level":"picky"}}"#,
        )
        .unwrap();
        let input = CheckInput {
            endpoint: "http://x",
            text: "hello",
            language: "de",
            ..Default::default()
        };
        let fields = build_fields(&input, &spec, "de", &[]);
        assert!(fields.contains(&("level".to_string(), "picky".to_string())));
        // A protocol that declares no language field simply does not send one.
        assert!(!fields.iter().any(|(k, _)| k == "language"));
    }

    // ---- Against a real socket ------------------------------------------
    //
    // What is left untested by the pure-function tests above is the request
    // itself: the URL it is built from, how its body is encoded, and what
    // happens to a reply that is not the success the happy path assumes. All
    // three are only observable through an actual connection, so these run
    // against a throwaway HTTP server on a loopback port rather than against a
    // stubbed client.

    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::mpsc::{self, Receiver};

    /// One canned reply in a server's script.
    struct Reply {
        status: u16,
        body: String,
        location: Option<String>,
    }

    fn ok(body: &str) -> Reply {
        Reply {
            status: 200,
            body: body.to_string(),
            location: None,
        }
    }

    fn moved_to(location: String) -> Reply {
        Reply {
            status: 307,
            body: String::new(),
            location: Some(location),
        }
    }

    /// What a request actually asked for, as the server saw it.
    struct Recorded {
        path: String,
        body: String,
    }

    struct TestServer {
        base: String,
        seen: Receiver<Recorded>,
    }

    impl TestServer {
        fn next(&self) -> Recorded {
            self.seen
                .recv_timeout(std::time::Duration::from_secs(10))
                .expect("expected a request the server never received")
        }

        /// No further request was made — how "did not re-ask" is asserted.
        fn is_done(&self) -> bool {
            self.seen
                .recv_timeout(std::time::Duration::from_millis(200))
                .is_err()
        }
    }

    /// Serve `replies` in order, one per connection, recording each request.
    fn serve(replies: Vec<Reply>) -> TestServer {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (tx, seen) = mpsc::channel();

        std::thread::spawn(move || {
            for reply in replies {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let recorded = read_request(&mut stream);
                let _ = tx.send(recorded);
                let location = reply
                    .location
                    .map(|to| format!("location: {to}\r\n"))
                    .unwrap_or_default();
                let response = format!(
                    "HTTP/1.1 {} STATUS\r\n{location}content-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                    reply.status,
                    reply.body.len(),
                    reply.body
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            }
        });

        TestServer { base, seen }
    }

    fn read_request(stream: &mut TcpStream) -> Recorded {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut request_line = String::new();
        reader.read_line(&mut request_line).unwrap();
        let path = request_line
            .split_whitespace()
            .nth(1)
            .unwrap_or("")
            .to_string();

        let mut length = 0usize;
        loop {
            let mut header = String::new();
            reader.read_line(&mut header).unwrap();
            if header.trim().is_empty() {
                break;
            }
            if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                length = value.trim().parse().unwrap_or(0);
            }
        }

        let mut body = vec![0u8; length];
        if length > 0 {
            reader.read_exact(&mut body).unwrap();
        }
        Recorded {
            path,
            body: String::from_utf8_lossy(&body).to_string(),
        }
    }

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        tauri::async_runtime::block_on(future)
    }

    /// An endpoint nothing is listening on, for the unreachable-server cases.
    fn dead_endpoint() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        format!("http://{address}")
    }

    fn input<'a>(endpoint: &'a str, language: &'a str) -> CheckInput<'a> {
        CheckInput {
            endpoint,
            api_key: None,
            username: None,
            language,
            text: "Dies ist ein Satzz.",
            disabled_categories: &[],
            preferred_variants: &[],
        }
    }

    #[test]
    fn posts_to_the_declared_path_and_returns_the_findings() {
        let server = serve(vec![ok(sample())]);
        let found = block_on(check(input(&server.base, "de-DE"), &languagetool())).unwrap();

        let request = server.next();
        assert_eq!(request.path, "/v2/check");
        // Form-encoded, as the protocol declares.
        assert!(
            request.body.contains("text=Dies+ist+ein+Satzz."),
            "{}",
            request.body
        );
        assert!(request.body.contains("language=de-DE"), "{}", request.body);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].from, 4);
    }

    #[test]
    fn sends_a_json_body_when_the_protocol_declares_json() {
        let mut protocol = languagetool();
        protocol.check.encoding = Encoding::Json;
        let server = serve(vec![ok(r#"{"matches":[]}"#)]);

        block_on(check(input(&server.base, "de-DE"), &protocol)).unwrap();

        let body: Value = serde_json::from_str(&server.next().body).unwrap();
        assert_eq!(body["text"], "Dies ist ein Satzz.");
        assert_eq!(body["language"], "de-DE");
    }

    #[test]
    fn reports_an_unsuccessful_status_rather_than_an_empty_result() {
        // Silently returning no findings would read as "your text is fine".
        let server = serve(vec![Reply {
            status: 500,
            body: "boom".to_string(),
            location: None,
        }]);
        let err = block_on(check(input(&server.base, "de-DE"), &languagetool())).unwrap_err();
        assert!(format!("{err}").contains("500"), "{err}");
    }

    #[test]
    fn reports_a_reply_that_is_not_json() {
        let server = serve(vec![ok("<html>not a checker</html>")]);
        let err = block_on(check(input(&server.base, "de-DE"), &languagetool())).unwrap_err();
        assert!(format!("{err}").contains("invalid"), "{err}");
    }

    #[test]
    fn reports_an_unreachable_server() {
        let endpoint = dead_endpoint();
        let err = block_on(check(input(&endpoint, "de-DE"), &languagetool())).unwrap_err();
        assert!(format!("{err}").contains("request failed"), "{err}");
    }

    #[test]
    fn refuses_plain_http_to_a_public_host() {
        // The request carries the note text and the API key.
        for endpoint in ["http://203.0.113.7:8081", "http://languagetool.example.com"] {
            let err = block_on(check(input(endpoint, "de-DE"), &languagetool())).unwrap_err();
            assert!(format!("{err}").contains("https://"), "{endpoint}: {err}");

            let result = block_on(test_connection(endpoint, None, None, &[], &languagetool()));
            assert!(!result.ok);
            assert!(result.detail.contains("https://"), "{}", result.detail);
        }
    }

    #[test]
    fn follows_no_redirect() {
        // Note text and key must not go on to an address the user never
        // entered, which may be plain http to anywhere.
        let elsewhere = dead_endpoint();
        let server = serve(vec![
            moved_to(format!("{elsewhere}/v2/check")),
            moved_to(format!("{elsewhere}/v2/languages")),
        ]);

        let err = block_on(check(input(&server.base, "de-DE"), &languagetool())).unwrap_err();
        assert!(format!("{err}").contains("307"), "{err}");
        server.next();

        let result = block_on(test_connection(
            &server.base,
            None,
            None,
            &[],
            &languagetool(),
        ));
        assert!(!result.ok);
        assert!(result.detail.contains("307"), "{}", result.detail);
        server.next();
    }

    #[test]
    fn keeps_the_plugin_path_on_the_users_server() {
        let mut protocol = languagetool();
        protocol.check.path = "@203.0.113.7/v2/check".to_string();
        let err = block_on(check(input("https://127.0.0.1:8081", "de-DE"), &protocol)).unwrap_err();
        assert!(format!("{err}").contains("leaves the server"), "{err}");

        let mut protocol = languagetool();
        protocol.probe.as_mut().unwrap().path = "@203.0.113.7/v2/languages".to_string();
        let result = block_on(test_connection(
            "https://127.0.0.1:8081",
            None,
            None,
            &[],
            &protocol,
        ));
        assert!(
            result.detail.contains("leaves the server"),
            "{}",
            result.detail
        );

        let mut protocol = languagetool();
        protocol.trim_endpoint_suffix = Some(".example.com".to_string());
        let err = block_on(check(input("https://lt.example.com", "de-DE"), &protocol)).unwrap_err();
        assert!(format!("{err}").contains("leaves the server"), "{err}");
    }

    #[test]
    fn believes_confident_detection_of_a_language_the_user_writes() {
        let server = serve(vec![ok(
            r#"{"matches":[{"message":"m","offset":0,"length":3}],
                "language":{"detectedLanguage":{"code":"de","confidence":0.99}}}"#,
        )]);
        let variants = vec!["de-DE".to_string()];
        let mut request = input(&server.base, AUTO_LANGUAGE);
        request.preferred_variants = &variants;

        let found = block_on(check(request, &languagetool())).unwrap();

        server.next();
        assert!(server.is_done(), "a believable detection must not re-ask");
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn believes_an_unconfident_detection_that_names_a_language_the_user_writes() {
        // The reported bug, with the numbers a real server produced for it: a
        // lone `Vertragsnummer` is detected as German at 0.462. The old floor
        // of 0.5 refused that and fell back to the first selected language,
        // which for a German-and-English user is a coin flip — and the flip
        // that lands on English underlines a perfectly good German compound.
        let server = serve(vec![ok(
            r#"{"matches":[],"language":{"detectedLanguage":{"code":"de-DE","confidence":0.462}}}"#,
        )]);
        let variants = vec!["en-US".to_string(), "de-DE".to_string()];
        let mut request = input(&server.base, AUTO_LANGUAGE);
        request.text = "Vertragsnummer";
        request.preferred_variants = &variants;

        block_on(check(request, &languagetool())).unwrap();

        let only = server.next();
        assert!(only.body.contains("language=auto"), "{}", only.body);
        assert!(
            server.is_done(),
            "an in-set detection must be taken at its word, not re-asked"
        );
    }

    #[test]
    fn believes_a_detection_with_no_confidence_reported_at_all() {
        // Confidence is no longer read, so a service that omits it is not
        // thereby distrusted — it used to default to 0.0 and be refused.
        let server = serve(vec![ok(
            r#"{"matches":[],"language":{"detectedLanguage":{"code":"de"}}}"#,
        )]);
        let variants = vec!["en-US".to_string(), "de-DE".to_string()];
        let mut request = input(&server.base, AUTO_LANGUAGE);
        request.preferred_variants = &variants;

        block_on(check(request, &languagetool())).unwrap();

        server.next();
        assert!(server.is_done());
    }

    #[test]
    fn re_asks_when_no_language_came_back_at_all() {
        // An empty code matches nothing in the list, so a reply carrying no
        // detection falls back rather than checking against ""; `same_language`
        // is what enforces that and this is the case that proves it.
        let server = serve(vec![ok(r#"{"matches":[]}"#), ok(r#"{"matches":[]}"#)]);
        let variants = vec!["de-DE".to_string()];
        let mut request = input(&server.base, AUTO_LANGUAGE);
        request.preferred_variants = &variants;

        block_on(check(request, &languagetool())).unwrap();

        server.next();
        assert!(server.next().body.contains("language=de-DE"));
    }

    #[test]
    fn the_first_preferred_variant_is_the_fallback_when_detection_misses() {
        // The order of the user's selected languages decides where an
        // out-of-set detection lands, so it is a contract with the frontend
        // and not an implementation detail.
        let server = serve(vec![
            ok(r#"{"matches":[],"language":{"detectedLanguage":{"code":"fr","confidence":0.99}}}"#),
            ok(r#"{"matches":[]}"#),
        ]);
        let variants = vec!["en-US".to_string(), "de-DE".to_string()];
        let mut request = input(&server.base, AUTO_LANGUAGE);
        request.preferred_variants = &variants;

        block_on(check(request, &languagetool())).unwrap();

        server.next();
        assert!(server.next().body.contains("language=en-US"));
    }

    #[test]
    fn asks_once_when_there_are_no_variants_to_fall_back_on() {
        // Nothing to name the language with, so the server's guess stands.
        // Also the indexing guard: variants[0] must never be reached on an
        // empty list.
        let server = serve(vec![ok(
            r#"{"matches":[],"language":{"detectedLanguage":{"code":"fr","confidence":0.99}}}"#,
        )]);
        let request = input(&server.base, AUTO_LANGUAGE);

        block_on(check(request, &languagetool())).unwrap();

        assert!(server.next().body.contains("language=auto"));
        assert!(server.is_done());
    }

    #[test]
    fn leaves_an_explicitly_named_language_alone() {
        // One selected language means the frontend names it rather than
        // sending `auto`, and there is nothing here to second-guess.
        let server = serve(vec![ok(
            r#"{"matches":[],"language":{"detectedLanguage":{"code":"fr","confidence":0.99}}}"#,
        )]);
        let mut request = input(&server.base, "de-DE");
        request.text = "Vertragsnummer";

        block_on(check(request, &languagetool())).unwrap();

        assert!(server.next().body.contains("language=de-DE"));
        assert!(server.is_done(), "a named language is never re-asked");
    }

    #[test]
    fn takes_the_reply_as_it_stands_without_a_detection_spec() {
        // Nothing declares where the detected language lives, so there is no
        // answer to second-guess and no reason to spend a second request.
        let mut protocol = languagetool();
        protocol.detection = None;
        let server = serve(vec![ok(r#"{"matches":[]}"#)]);
        let variants = vec!["de-DE".to_string()];
        let mut request = input(&server.base, AUTO_LANGUAGE);
        request.preferred_variants = &variants;

        block_on(check(request, &protocol)).unwrap();

        assert!(server.next().body.contains("language=auto"));
        assert!(server.is_done());
    }

    #[test]
    fn re_asks_by_name_when_detection_lands_outside_what_the_user_writes() {
        // The failure this exists to stop: German prose checked against French.
        let server = serve(vec![
            ok(r#"{"matches":[],"language":{"detectedLanguage":{"code":"fr","confidence":0.99}}}"#),
            ok(r#"{"matches":[{"message":"m","offset":0,"length":3}]}"#),
        ]);
        let variants = vec!["de-DE".to_string()];
        let mut request = input(&server.base, AUTO_LANGUAGE);
        request.preferred_variants = &variants;

        let found = block_on(check(request, &languagetool())).unwrap();

        server.next();
        let retry = server.next();
        assert!(retry.body.contains("language=de-DE"), "{}", retry.body);
        // The re-ask names the language, so variants are no longer sent.
        assert!(!retry.body.contains("preferredVariants"), "{}", retry.body);
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn sends_the_selected_languages_alongside_auto() {
        // Narrowing the guess to what the user writes is the whole reason
        // detection is usable at all: it is the difference between "which of
        // the world's languages is this" and "which of these two".
        let server = serve(vec![ok(
            r#"{"matches":[],"language":{"detectedLanguage":{"code":"de","confidence":0.43}}}"#,
        )]);
        let variants = vec!["de-DE".to_string(), "en-US".to_string()];
        let mut request = input(&server.base, AUTO_LANGUAGE);
        request.preferred_variants = &variants;

        block_on(check(request, &languagetool())).unwrap();

        let first = server.next();
        assert!(
            first.body.contains("preferredVariants=de-DE%2Cen-US"),
            "{}",
            first.body
        );
        assert!(server.is_done());
    }

    #[test]
    fn test_connection_counts_the_languages_a_server_offers() {
        let server = serve(vec![ok(
            r#"[{"longCode":"de-DE","code":"de"},{"longCode":"en-US","code":"en"}]"#,
        )]);

        let result = block_on(test_connection(
            &server.base,
            None,
            None,
            &["de-DE".to_string()],
            &languagetool(),
        ));

        assert_eq!(server.next().path, "/v2/languages");
        assert!(result.ok);
        assert!(result.detail.contains('2'), "{}", result.detail);
        assert!(result.missing_languages.is_empty());
    }

    #[test]
    fn test_connection_names_the_languages_the_server_lacks() {
        // A reachable container that simply lacks the language you write in is
        // the most useful thing this test can report.
        let server = serve(vec![ok(r#"[{"longCode":"en-US","code":"en"}]"#)]);

        let result = block_on(test_connection(
            &server.base,
            None,
            None,
            &["de-DE".to_string(), "en-GB".to_string()],
            &languagetool(),
        ));

        assert!(result.ok);
        assert_eq!(result.missing_languages, vec!["de-DE".to_string()]);
    }

    #[test]
    fn test_connection_reports_an_unsuccessful_probe() {
        let server = serve(vec![Reply {
            status: 404,
            body: "nope".to_string(),
            location: None,
        }]);

        let result = block_on(test_connection(
            &server.base,
            None,
            None,
            &[],
            &languagetool(),
        ));

        assert!(!result.ok);
        assert!(result.detail.contains("404"), "{}", result.detail);
    }

    #[test]
    fn test_connection_reports_reaching_something_that_is_not_the_service() {
        // Usually a proxy or the wrong port.
        let server = serve(vec![ok("<html>hello</html>")]);

        let result = block_on(test_connection(
            &server.base,
            None,
            None,
            &[],
            &languagetool(),
        ));

        assert!(!result.ok);
        assert!(
            result.detail.contains("not the expected server"),
            "{}",
            result.detail
        );
    }

    #[test]
    fn test_connection_reports_an_unreachable_server() {
        let result = block_on(test_connection(
            &dead_endpoint(),
            None,
            None,
            &[],
            &languagetool(),
        ));
        assert!(!result.ok);
        assert!(!result.detail.is_empty());
    }

    #[test]
    fn test_connection_verifies_credentials_in_a_language_the_server_offers() {
        let server = serve(vec![
            ok(r#"[{"longCode":"de-DE","code":"de"}]"#),
            ok(r#"{"matches":[]}"#),
        ]);

        let result = block_on(test_connection(
            &server.base,
            Some("key"),
            Some("user"),
            &["de-DE".to_string()],
            &languagetool(),
        ));

        server.next();
        let verify = server.next();
        assert_eq!(verify.path, "/v2/check");
        assert!(verify.body.contains("language=de-DE"), "{}", verify.body);
        // A fixed probe string — never the user's writing.
        assert!(verify.body.contains("text=test"), "{}", verify.body);
        assert!(verify.body.contains("apiKey=key"), "{}", verify.body);
        assert!(result.ok);
    }

    #[test]
    fn test_connection_fails_when_the_credentials_are_refused() {
        let server = serve(vec![
            ok(r#"[{"longCode":"de-DE","code":"de"}]"#),
            Reply {
                status: 403,
                body: "denied".to_string(),
                location: None,
            },
        ]);

        let result = block_on(test_connection(
            &server.base,
            Some("key"),
            Some("user"),
            &["de-DE".to_string()],
            &languagetool(),
        ));

        assert!(!result.ok);
        assert!(result.detail.contains("403"), "{}", result.detail);
    }

    #[test]
    fn test_connection_skips_the_probe_when_no_credentials_are_supplied() {
        let server = serve(vec![ok(r#"[{"longCode":"de-DE","code":"de"}]"#)]);

        let result = block_on(test_connection(
            &server.base,
            None,
            Some("user"),
            &[],
            &languagetool(),
        ));

        server.next();
        assert!(
            server.is_done(),
            "a key-less server needs no second request"
        );
        assert!(result.ok);
    }

    #[test]
    fn falls_back_to_the_check_path_when_no_probe_is_declared() {
        let mut protocol = languagetool();
        protocol.probe = None;
        let server = serve(vec![ok(r#"{"matches":[]}"#)]);

        let result = block_on(test_connection(&server.base, None, None, &[], &protocol));

        let request = server.next();
        assert_eq!(request.path, "/v2/check");
        assert!(request.body.contains("text=test"), "{}", request.body);
        assert!(result.ok);
        assert_eq!(result.detail, "server reachable");
    }

    #[test]
    fn reports_a_failure_from_the_check_path_fallback() {
        let mut protocol = languagetool();
        protocol.probe = None;

        let result = block_on(test_connection(
            &dead_endpoint(),
            None,
            None,
            &[],
            &protocol,
        ));

        assert!(!result.ok);
        assert!(
            result.detail.contains("request failed"),
            "{}",
            result.detail
        );
    }

    #[test]
    fn the_check_command_carries_its_arguments_through() {
        // The command layer is a shape conversion — owned strings in, borrowed
        // ones out — and getting it wrong drops a field silently.
        let server = serve(vec![ok(sample())]);

        let found = block_on(check_command(
            server.base.clone(),
            Some("key".into()),
            Some("user".into()),
            "de-DE".into(),
            "Ein Satzz.".into(),
            vec!["WHITESPACE".into()],
            vec![],
            languagetool(),
        ))
        .unwrap();

        let request = server.next();
        assert!(request.body.contains("apiKey=key"), "{}", request.body);
        assert!(request.body.contains("username=user"), "{}", request.body);
        assert!(
            request.body.contains("disabledCategories=WHITESPACE"),
            "{}",
            request.body
        );
        assert_eq!(found.len(), 2);
    }

    #[test]
    fn the_test_connection_command_carries_its_arguments_through() {
        let server = serve(vec![ok(r#"[{"longCode":"de-DE","code":"de"}]"#)]);

        let result = block_on(test_connection_command(
            server.base.clone(),
            None,
            None,
            vec!["en-US".into()],
            languagetool(),
        ));

        assert_eq!(server.next().path, "/v2/languages");
        assert!(result.ok);
        assert_eq!(result.missing_languages, vec!["en-US".to_string()]);
    }
}
