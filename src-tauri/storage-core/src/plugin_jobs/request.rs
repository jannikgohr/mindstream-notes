//! The request a job's `prepare` returns, checked the same way in both
//! hosts before it is sent: shape, sizes, and the origin of the setting the
//! manifest names as its destination.

use serde::{Deserialize, Serialize};

pub const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
pub const MAX_TIMEOUT_MS: u64 = 300_000;
pub const DEFAULT_TIMEOUT_MS: u64 = 60_000;
pub const NOT_SET: &str = "server URL not set";
pub const CHANGED: &str = "server URL changed";

/// A header the host fills from one of the plugin's settings, such as an
/// API key. The plugin never sees the value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingHeader {
    pub header: String,
    pub from_setting: String,
    #[serde(default)]
    pub prefix: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    pub method: String,
    pub url: String,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub accept: Option<String>,
    #[serde(default)]
    pub headers: Vec<SettingHeader>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

/// What `prepare` returned: a request and context, or nothing to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Prepared {
    Done,
    Send {
        request: Request,
        context: serde_json::Value,
    },
}

const FORBIDDEN_HEADERS: [&str; 7] = [
    "host",
    "cookie",
    "content-length",
    "transfer-encoding",
    "connection",
    "content-type",
    "accept",
];

fn header_value_ok(value: &str) -> bool {
    value.len() <= 1024 && !value.chars().any(|c| c.is_control())
}

/// Checks `prepare`'s output. `destination` is the current value of the
/// setting the manifest names, or `None` when it has none.
pub fn check(output: &serde_json::Value, destination: Option<&str>) -> Result<Prepared, String> {
    if output.is_null() {
        return Ok(Prepared::Done);
    }
    let fields = output
        .as_object()
        .ok_or("prepare must return null or { request, context }")?;
    if fields.keys().any(|k| k != "request" && k != "context") {
        return Err("prepare must return null or { request, context }".into());
    }
    let context = fields.get("context").cloned().unwrap_or_default();
    if context.to_string().len() > super::MAX_CONTEXT_BYTES {
        return Err(format!(
            "the job's context is more than the {} bytes allowed",
            super::MAX_CONTEXT_BYTES
        ));
    }
    let request: Request =
        serde_json::from_value(fields.get("request").cloned().unwrap_or_default())
            .map_err(|e| format!("the job's request is malformed: {e}"))?;
    if request.method != "GET" && request.method != "POST" {
        return Err("a request's method is GET or POST".into());
    }
    if request
        .body
        .as_ref()
        .is_some_and(|b| b.len() > MAX_BODY_BYTES)
    {
        return Err(format!("a request body is at most {MAX_BODY_BYTES} bytes"));
    }
    if request.method == "GET" && request.body.is_some() {
        return Err("a GET request has no body".into());
    }
    if request
        .timeout_ms
        .is_some_and(|t| t == 0 || t > MAX_TIMEOUT_MS)
    {
        return Err(format!("a request's timeout is 1 to {MAX_TIMEOUT_MS} ms"));
    }
    for value in [&request.content_type, &request.accept]
        .into_iter()
        .flatten()
    {
        if !header_value_ok(value) {
            return Err("a header value is too long or has control characters".into());
        }
    }
    for header in &request.headers {
        let name = header.header.to_ascii_lowercase();
        if name.is_empty()
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || FORBIDDEN_HEADERS.contains(&name.as_str())
            || !header_value_ok(&header.prefix)
        {
            return Err(format!("header '{}' cannot be set", header.header));
        }
    }
    same_origin(&request.url, destination)?;
    Ok(Prepared::Send { request, context })
}

/// The URL's origin must equal the destination setting's origin now, not
/// when the job was queued.
#[cfg(not(target_arch = "wasm32"))]
pub fn same_origin(url: &str, destination: Option<&str>) -> Result<(), String> {
    let destination = destination
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .ok_or(NOT_SET)?;
    let origin = |raw: &str| {
        url::Url::parse(raw)
            .ok()
            .filter(|u| matches!(u.scheme(), "http" | "https") && u.host().is_some())
            .map(|u| u.origin())
    };
    let allowed = origin(destination).ok_or("the server URL is not an http or https URL")?;
    let credentials = url::Url::parse(url)
        .map(|u| !u.username().is_empty() || u.password().is_some())
        .unwrap_or(false);
    if credentials || origin(url) != Some(allowed) {
        return Err(CHANGED.into());
    }
    Ok(())
}

/// The URL's origin must equal the destination setting's origin now, not
/// when the job was queued. Uses the browser's WHATWG URL parser so IDNA and
/// port normalization match `fetch()`.
#[cfg(target_arch = "wasm32")]
pub fn same_origin(url: &str, destination: Option<&str>) -> Result<(), String> {
    let destination = destination
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .ok_or(NOT_SET)?;
    let parse = |raw: &str| -> Option<(String, bool)> {
        let parsed = web_sys::Url::new(raw).ok()?;
        let protocol = parsed.protocol();
        if protocol != "http:" && protocol != "https:" {
            return None;
        }
        let origin = parsed.origin();
        if origin.is_empty() || origin == "null" {
            return None;
        }
        let has_userinfo = !parsed.username().is_empty() || !parsed.password().is_empty();
        Some((origin, has_userinfo))
    };
    let (allowed, _) = parse(destination).ok_or("the server URL is not an http or https URL")?;
    let Some((candidate, has_userinfo)) = parse(url) else {
        return Err(CHANGED.into());
    };
    if has_userinfo || candidate != allowed {
        return Err(CHANGED.into());
    }
    Ok(())
}

/// Whether a response status is retried: 5xx, 408 and 429. Network errors
/// and timeouts are retried too; size errors are not.
pub fn retryable_status(status: u16) -> bool {
    status >= 500 || status == 408 || status == 429
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn post(url: &str) -> serde_json::Value {
        json!({ "request": { "method": "POST", "url": url, "body": "{}" }, "context": { "page": "a" } })
    }

    #[test]
    fn the_url_must_share_the_settings_origin_when_sent() {
        let ok = check(
            &post("http://192.168.1.5:11434/v1/chat"),
            Some("http://192.168.1.5:11434/v1"),
        );
        assert!(matches!(ok, Ok(Prepared::Send { .. })));
        // Default ports and equivalent IDNA hosts share an origin.
        assert!(same_origin(
            "https://api.example.com:443/v1",
            Some("https://api.example.com")
        )
        .is_ok());
        assert!(same_origin(
            "https://xn--bcher-kva.example/v1",
            Some("https://bücher.example")
        )
        .is_ok());

        for (url, destination) in [
            ("http://192.168.1.5:8080/v1", "http://192.168.1.5:11434"),
            ("https://192.168.1.5:11434/v1", "http://192.168.1.5:11434"),
            ("http://evil.example/v1", "http://192.168.1.5:11434"),
            (
                "http://user:pw@192.168.1.5:11434",
                "http://192.168.1.5:11434",
            ),
            ("file:///etc/passwd", "http://192.168.1.5:11434"),
        ] {
            assert_eq!(
                same_origin(url, Some(destination)),
                Err(CHANGED.into()),
                "{url}"
            );
        }
        assert_eq!(same_origin("http://a.example", None), Err(NOT_SET.into()));
        assert_eq!(
            same_origin("http://a.example", Some("  ")),
            Err(NOT_SET.into())
        );
        assert!(same_origin("http://a.example", Some("ftp://a.example")).is_err());
    }

    #[test]
    fn requests_are_checked_for_shape_and_size() {
        let d = Some("http://h");
        assert_eq!(check(&json!(null), d), Ok(Prepared::Done));
        let refused = [
            json!({ "request": { "method": "PUT", "url": "http://h" } }),
            json!({ "request": { "method": "GET", "url": "http://h", "body": "x" } }),
            json!({ "request": { "method": "POST", "url": "http://h", "timeoutMs": 300_001 } }),
            json!({ "request": { "method": "POST", "url": "http://h", "headers": [{ "header": "cookie", "fromSetting": "k" }] } }),
            json!({ "request": { "method": "POST", "url": "http://h", "headers": [{ "header": "x-key", "fromSetting": "k", "prefix": "a\nb" }] } }),
            json!({ "request": { "method": "POST", "url": "http://h", "extra": 1 } }),
            json!({ "request": { "method": "POST", "url": "http://h" }, "other": 1 }),
            json!({ "request": { "method": "POST", "url": "http://h", "body": "x".repeat(MAX_BODY_BYTES + 1) } }),
            json!({ "request": { "method": "POST", "url": "http://h" }, "context": "x".repeat(super::super::MAX_CONTEXT_BYTES) }),
        ];
        for output in refused {
            assert!(check(&output, d).is_err(), "{output}");
        }
        let with_key = json!({ "request": { "method": "POST", "url": "http://h/x",
            "headers": [{ "header": "Authorization", "fromSetting": "apiKey", "prefix": "Bearer " }] } });
        assert!(check(&with_key, d).is_ok());
    }

    #[test]
    fn server_errors_timeouts_and_rate_limits_are_retried() {
        for status in [500, 503, 408, 429] {
            assert!(retryable_status(status), "{status}");
        }
        for status in [200, 400, 401, 404, 413] {
            assert!(!retryable_status(status), "{status}");
        }
    }
}
