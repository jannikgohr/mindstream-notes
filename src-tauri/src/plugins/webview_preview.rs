//! The document a plugin's `render.webview` preview runs in, served under the
//! `msn-preview:` scheme.
//!
//! A srcdoc or blob frame inherits the app's CSP, which runs no inline script
//! and no `blob:` module, so the preview gets a document of its own with its
//! own policy. Two frames deep: this document only relays messages, and the
//! plugin's code runs in a sandboxed srcdoc child that inherits this policy.
//! The child cannot navigate this document, and this document's `frame-src`
//! (via `default-src 'none'`) stops the child navigating itself anywhere, so
//! the app's `frame-src https:` never applies to plugin code.

use std::borrow::Cow;
use std::sync::LazyLock;

use base64::Engine as _;
use sha2::{Digest, Sha256};
use tauri::http::{header, Request, Response};

use super::preview_service::{query_param, sanitize_css_color};

/// Registered in `lib.rs`; the app CSP's `frame-src` names it.
pub const PREVIEW_SCHEME: &str = "msn-preview";

/// The HTML parser turns CR and CRLF into LF before CSP hashes an inline
/// script, so a checkout with CRLF endings must hash and serve the text the
/// parser will see.
fn as_parsed(script: &str) -> String {
    script.replace("\r\n", "\n").replace('\r', "\n")
}

static HOST_SCRIPT: LazyLock<String> =
    LazyLock::new(|| as_parsed(include_str!("webview_preview_host.js")));
static FRAME_SCRIPT: LazyLock<String> =
    LazyLock::new(|| as_parsed(include_str!("webview_preview_frame.js")));

static SCRIPT_HASHES: LazyLock<String> = LazyLock::new(|| {
    [&*HOST_SCRIPT, &*FRAME_SCRIPT]
        .iter()
        .map(|script| {
            let digest = Sha256::digest(script.as_bytes());
            format!(
                "'sha256-{}'",
                base64::engine::general_purpose::STANDARD.encode(digest)
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
});

fn policy(allow_eval: bool) -> String {
    let eval = if allow_eval { " 'unsafe-eval'" } else { "" };
    format!(
        "default-src 'none'; script-src {} blob: 'wasm-unsafe-eval'{eval}; \
         style-src 'unsafe-inline'; img-src blob: data:; font-src blob: data:; \
         worker-src blob:; connect-src 'none'; base-uri 'none'; form-action 'none'",
        *SCRIPT_HASHES
    )
}

fn escape_attribute(value: &str) -> String {
    value.replace('&', "&amp;").replace('"', "&quot;")
}

fn document(bg: &str, fg: &str) -> String {
    let frame = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <style>html,body,#plugin-preview-root{{height:100%;margin:0}}\
         body{{background:{bg};color:{fg};font:15px/1.55 system-ui,sans-serif}}</style>\
         </head><body><div id=\"plugin-preview-root\"></div>\
         <script>{}</script></body></html>",
        *FRAME_SCRIPT
    );
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <style>html,body,iframe{{display:block;width:100%;height:100%;margin:0;border:0}}\
         body{{background:{bg}}}</style></head><body>\
         <iframe id=\"plugin-preview-frame\" sandbox=\"allow-scripts\" srcdoc=\"{}\"></iframe>\
         <script>{}</script></body></html>",
        escape_attribute(&frame),
        *HOST_SCRIPT
    )
}

/// `msn-preview://localhost/webview?bg=…&fg=…[&eval=1]`.
pub fn serve(request: Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let builder = Response::builder()
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store");
    let response = if request.uri().path() == "/webview" {
        let query = request.uri().query();
        let bg = sanitize_css_color(&query_param(query, "bg").unwrap_or_default());
        let fg = sanitize_css_color(&query_param(query, "fg").unwrap_or_default());
        let allow_eval = query_param(query, "eval").as_deref() == Some("1");
        builder
            .status(200)
            .header(header::CONTENT_SECURITY_POLICY, policy(allow_eval))
            .body(Cow::Owned(document(&bg, &fg).into_bytes()))
    } else {
        builder
            .status(404)
            .header(header::CONTENT_SECURITY_POLICY, "default-src 'none'")
            .body(Cow::Borrowed(&b""[..]))
    };
    response.unwrap_or_else(|_| Response::new(Cow::Borrowed(&b""[..])))
}

/// No CSP directive covers WebRTC, so a preview frame could reach the network
/// through it. WebKitGTK plans to turn it on by default and the app uses none,
/// so every webview has it off. Older WebKitGTK has no such setting.
#[cfg(target_os = "linux")]
pub fn without_webrtc<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("webview-preview")
        .on_webview_ready(|webview| {
            let result = webview.with_webview(|platform| {
                use gtk::glib::prelude::ObjectExt;
                use webkit2gtk::WebViewExt;
                if let Some(settings) = platform.inner().settings() {
                    if settings.find_property("enable-webrtc").is_some() {
                        settings.set_property("enable-webrtc", false);
                    }
                }
            });
            if let Err(err) = result {
                log::warn!("[webview-preview] could not turn WebRTC off: {err}");
            }
        })
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(uri: &str) -> Response<Cow<'static, [u8]>> {
        serve(Request::builder().uri(uri).body(Vec::new()).unwrap())
    }

    fn csp(response: &Response<Cow<'static, [u8]>>) -> String {
        response.headers()[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .to_string()
    }

    #[test]
    fn the_policy_runs_only_its_own_two_scripts_and_reaches_nothing() {
        let response = get("msn-preview://localhost/webview?bg=%23000&fg=red");
        assert_eq!(response.status(), 200);
        let policy = csp(&response);
        let script_src = policy
            .split(';')
            .find(|d| d.trim().starts_with("script-src"))
            .unwrap();
        assert_eq!(script_src.matches("'sha256-").count(), 2, "{policy}");
        assert!(!script_src.contains("'unsafe-inline'"), "{policy}");
        assert!(!script_src.contains("'unsafe-eval'"), "{policy}");
        assert!(policy.starts_with("default-src 'none';"), "{policy}");
        assert!(!policy.contains("frame-src"), "{policy}");
        assert!(policy.contains("connect-src 'none'"), "{policy}");
        let eval = csp(&get("msn-preview://localhost/webview?eval=1"));
        assert!(eval.contains("'unsafe-eval'"), "{eval}");
    }

    #[test]
    fn the_hashed_scripts_are_the_ones_in_the_document() {
        let body =
            String::from_utf8(get("http://msn-preview.localhost/webview").body().to_vec()).unwrap();
        assert!(body.contains(&format!("<script>{}</script>", *HOST_SCRIPT)));
        let srcdoc = body
            .split("srcdoc=\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .unwrap();
        let frame = srcdoc.replace("&quot;", "\"").replace("&amp;", "&");
        assert!(frame.contains(&format!("<script>{}</script>", *FRAME_SCRIPT)));
        assert!(!HOST_SCRIPT.contains("</script") && !FRAME_SCRIPT.contains("</script"));
    }

    #[test]
    fn scripts_are_hashed_with_the_line_endings_the_parser_sees() {
        assert_eq!(as_parsed("a\r\nb\rc\n"), "a\nb\nc\n");
    }

    #[test]
    fn theme_colours_cannot_break_out_of_the_style() {
        let body = String::from_utf8(
            get("msn-preview://localhost/webview?bg=red%7D%3C%2Fstyle%3E&fg=blue")
                .body()
                .to_vec(),
        )
        .unwrap();
        assert!(!body.contains("red}"));
        assert!(body.contains("color:blue"));
    }

    #[test]
    fn other_paths_are_not_found() {
        assert_eq!(get("msn-preview://localhost/?session=x").status(), 404);
    }
}
