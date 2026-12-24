//! The browser app, served at the server's own origin.
//!
//! The files are the output of `pnpm build:browser`, read from a directory
//! the container image fills from the same checkout as the server. Every path
//! the server's own routes do not take is the app's: a file when one is
//! there, and otherwise `index.html`, which routes on the client. Paths under
//! the server's own namespaces never reach the app, so a mistyped API call
//! still gets the API's 404 rather than a page.

use std::path::{Path, PathBuf};

use axum::extract::{Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use sha2::{Digest, Sha256};
use tower::ServiceExt;
use tower_http::services::{ServeDir, ServeFile};

use crate::AppState;

/// First path segments that belong to the server, whatever comes after.
const SERVER_NAMESPACES: [&str; 4] = ["api", "admin", "join", "healthz"];

/// Where SvelteKit puts files whose names carry a hash of their content.
const IMMUTABLE_PREFIX: &str = "/_app/immutable/";

pub struct WebApp {
    dir: PathBuf,
    index: PathBuf,
    policy: HeaderValue,
}

impl WebApp {
    /// Reads the build in `dir`, which has to hold an `index.html`.
    pub async fn load(dir: &Path) -> std::io::Result<Self> {
        let index = dir.join("index.html");
        let is_file = match tokio::fs::metadata(&index).await {
            Ok(found) => found.is_file(),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
            Err(err) => return Err(err),
        };
        if !is_file {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!(
                    "{} has no index.html file. Point MINDSTREAM_WEB_DIR at the output of \
                     `pnpm build:browser`, or set MINDSTREAM_WEB_APP=false to serve no web app.",
                    dir.display()
                ),
            ));
        }
        let mut hashes = Vec::new();
        for page in html_files(dir).await? {
            let html = tokio::fs::read_to_string(&page).await?;
            for script in inline_scripts(&html) {
                let hash = format!("'sha256-{}'", STANDARD.encode(Sha256::digest(script)));
                if !hashes.contains(&hash) {
                    hashes.push(hash);
                }
            }
        }
        let policy = HeaderValue::from_str(&content_security_policy(&hashes))
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        Ok(Self {
            dir: dir.to_owned(),
            index,
            policy,
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

/// What the Tauri app allows its web view, less the schemes only Tauri has.
/// The inline scripts SvelteKit writes into its pages are allowed by hash,
/// as Tauri does. Wasm compiles in the page and its workers, the storage
/// engine and plugins included. Handwriting recognition fetches a server the
/// user picks straight from the page, where Tauri fetches it natively, so
/// connections may go anywhere. Live editing opens the note's room as a
/// socket, which `'self'` does not cover in every browser.
/// The build's own pages carry the same policy (scripts/browser/page-policy.mjs),
/// and a page has to satisfy both, so change them together.
fn content_security_policy(script_hashes: &[String]) -> String {
    let mut script_src = String::from("'self' 'wasm-unsafe-eval'");
    for hash in script_hashes {
        script_src.push(' ');
        script_src.push_str(hash);
    }
    format!(
        "default-src 'self'; script-src {script_src}; style-src 'self' 'unsafe-inline'; \
         img-src 'self' data: blob: https:; font-src 'self' data:; \
         media-src 'self' data: blob:; worker-src 'self' blob:; \
         connect-src 'self' data: blob: http: https: ws: wss:; frame-src 'self' https:; \
         object-src 'none'; base-uri 'self'; form-action 'none'; frame-ancestors 'none'"
    )
}

async fn html_files(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_owned()];
    while let Some(dir) = pending.pop() {
        let mut entries = tokio::fs::read_dir(&dir).await?;
        while let Some(entry) = entries.next_entry().await? {
            let path = entry.path();
            if entry.file_type().await?.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|ext| ext == "html") {
                found.push(path);
            }
        }
    }
    Ok(found)
}

/// The bodies of the `<script>` elements in `html` that have no `src`.
fn inline_scripts(html: &str) -> Vec<&str> {
    let lower = html.to_ascii_lowercase();
    let mut scripts = Vec::new();
    let mut at = 0;
    while let Some(start) = lower[at..].find("<script").map(|found| at + found) {
        let Some(tag_end) = lower[start..].find('>').map(|found| start + found) else {
            break;
        };
        let body_start = tag_end + 1;
        let Some(body_end) = lower[body_start..]
            .find("</script")
            .map(|found| body_start + found)
        else {
            break;
        };
        let has_src = lower[start + "<script".len()..tag_end]
            .split_ascii_whitespace()
            .any(|attribute| attribute.starts_with("src="));
        if !has_src {
            scripts.push(&html[body_start..body_end]);
        }
        at = body_end;
    }
    scripts
}

fn belongs_to_server(path: &str) -> bool {
    let first = path.trim_start_matches('/').split('/').next().unwrap_or("");
    SERVER_NAMESPACES.contains(&first)
}

/// A path whose last segment has no extension is a page the client routes,
/// and gets `index.html` when no file is there. A missing script or image is
/// a 404, not a page in its place.
fn is_page(path: &str) -> bool {
    let last = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    !last.contains('.')
}

pub async fn serve(State(state): State<AppState>, request: Request) -> Response {
    let Some(web) = state.web.as_ref() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let path = request.uri().path().to_owned();
    if belongs_to_server(&path) {
        return StatusCode::NOT_FOUND.into_response();
    }
    // The image puts a brotli and a gzip copy beside each text file.
    let files = ServeDir::new(&web.dir)
        .precompressed_br()
        .precompressed_gzip();
    let result = if is_page(&path) && !path.starts_with(IMMUTABLE_PREFIX) {
        let index = ServeFile::new(&web.index)
            .precompressed_br()
            .precompressed_gzip();
        files.fallback(index).oneshot(request).await
    } else {
        files.oneshot(request).await
    };
    let mut response = match result {
        Ok(response) => response.map(axum::body::Body::new),
        Err(never) => match never {},
    };
    let cache = if path.starts_with(IMMUTABLE_PREFIX) && response.status().is_success() {
        "public, max-age=31536000, immutable"
    } else {
        // Revalidated on every load, so a new release takes effect at once:
        // index.html, the service worker, and the files kept under fixed
        // names.
        "no-cache"
    };
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    headers.insert(header::CONTENT_SECURITY_POLICY, web.policy.clone());
    headers.insert(header::VARY, HeaderValue::from_static("accept-encoding"));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_namespaces_never_reach_the_app() {
        for path in [
            "/api",
            "/api/",
            "/api/v1/nothing/",
            "/api/v2/info/",
            "/admin/v1/account/x/",
            "/join/",
            "/healthz",
            "/healthz/",
        ] {
            assert!(belongs_to_server(path), "{path}");
        }
        for path in ["/", "/notes/1", "/apis", "/_app/immutable/a.js", "/joined"] {
            assert!(!belongs_to_server(path), "{path}");
        }
    }

    #[test]
    fn only_extensionless_paths_fall_back_to_the_page() {
        assert!(is_page("/"));
        assert!(is_page("/vault-picker"));
        assert!(is_page("/notes/abc/"));
        assert!(!is_page("/_app/immutable/chunks/missing.js"));
        assert!(!is_page("/favicon.ico"));
        assert!(!is_page("/_app/missing.js/"));
        assert!(!is_page("/missing.js//"));
    }

    #[test]
    fn inline_scripts_are_found_and_external_ones_left_out() {
        let html = "<html><head><script type=\"module\" src=\"/a.js\"></script>\
                    <SCRIPT>one()</SCRIPT></head><body><script>\n two() \n</script>\
                    <script\nsrc='/b.js'></script></body></html>";
        assert_eq!(inline_scripts(html), vec!["one()", "\n two() \n"]);
    }
}
