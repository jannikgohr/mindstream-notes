//! The browser app the server hosts at its own origin, next to its own
//! routes.

mod common;

use std::path::PathBuf;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use mindstream_server::{AppState, Config, Role};
use sha2::{Digest, Sha256};

const BOOT_SCRIPT: &str = "window.booted = true;";

/// A stand-in for the output of `pnpm build:browser`.
fn web_build() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "mindstream-web-test-{}-{}",
        std::process::id(),
        common::unique()
    ));
    std::fs::create_dir_all(dir.join("_app/immutable/entry")).unwrap();
    std::fs::write(
        dir.join("index.html"),
        format!(
            "<!doctype html><html><head><script type=\"module\" src=\"/_app/immutable/entry/app.abc.js\"></script>\
             </head><body>the app<script>{BOOT_SCRIPT}</script></body></html>"
        ),
    )
    .unwrap();
    std::fs::write(dir.join("_app/immutable/entry/app.abc.js"), "export {};").unwrap();
    std::fs::write(dir.join("_app/version.json"), "{}").unwrap();
    std::fs::write(dir.join("service-worker.js"), "self;").unwrap();
    dir
}

async fn get(url: &str, path: &str) -> (u16, reqwest::header::HeaderMap, String) {
    let response = common::http()
        .get(format!("{url}{path}"))
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    (status, headers, response.text().await.unwrap())
}

fn header<'a>(headers: &'a reqwest::header::HeaderMap, name: &str) -> &'a str {
    headers
        .get(name)
        .map(|value| value.to_str().unwrap())
        .unwrap_or("")
}

#[tokio::test]
async fn app_is_served_around_the_servers_own_routes() {
    let dir = web_build();
    let url = common::start_server(move |config| config.web_dir = Some(dir));

    // The page, at the root and at any path the client routes.
    for path in ["/", "/notes/some-id", "/vault-picker"] {
        let (status, headers, body) = get(&url, path).await;
        assert_eq!(status, 200, "{path}");
        assert!(body.contains("the app"), "{path}: {body}");
        assert_eq!(header(&headers, "cache-control"), "no-cache", "{path}");
    }

    // Its inline script runs under the policy, and nothing else inline does.
    let (_, headers, _) = get(&url, "/").await;
    let policy = header(&headers, "content-security-policy");
    let scripts = policy
        .split(';')
        .find(|directive| directive.trim().starts_with("script-src "))
        .unwrap_or_else(|| panic!("no script-src in {policy}"));
    let hash = format!("'sha256-{}'", STANDARD.encode(Sha256::digest(BOOT_SCRIPT)));
    assert!(scripts.contains(&hash), "{scripts}");
    assert!(!scripts.contains("unsafe-inline"), "{scripts}");
    // Live editing talks to the note's room over a socket.
    let connect = policy
        .split(';')
        .find(|directive| directive.trim().starts_with("connect-src "))
        .unwrap_or_else(|| panic!("no connect-src in {policy}"));
    assert!(
        connect.contains(" ws: ") && connect.contains(" wss:"),
        "{connect}"
    );

    // Hashed files are kept for good; everything else is checked each load.
    let (status, headers, _) = get(&url, "/_app/immutable/entry/app.abc.js").await;
    assert_eq!(status, 200);
    assert_eq!(
        header(&headers, "cache-control"),
        "public, max-age=31536000, immutable"
    );
    for path in ["/service-worker.js", "/_app/version.json"] {
        let (status, headers, _) = get(&url, path).await;
        assert_eq!(status, 200, "{path}");
        assert_eq!(header(&headers, "cache-control"), "no-cache", "{path}");
    }

    // A missing file is missing, not the page in its place, and nothing
    // under the hashed files is ever the page.
    for path in ["/_app/immutable/entry/gone.js", "/_app/immutable/"] {
        let (status, _, body) = get(&url, path).await;
        assert_eq!(status, 404, "{path}");
        assert!(!body.contains("the app"), "{path}");
    }

    // The server's namespaces never fall through to the app.
    for path in [
        "/api/v1/no-such-route/",
        "/api/v2/mindstream/info/",
        "/api",
        "/admin/v1/account/someone/",
        "/join/",
    ] {
        let (status, _, body) = get(&url, path).await;
        assert_eq!(status, 404, "{path}");
        assert!(body.is_empty(), "{path}: {body}");
    }

    // And the server's routes answer as they did.
    let (status, headers, body) = get(&url, "/api/v1/mindstream/info/").await;
    assert_eq!(status, 200);
    assert_eq!(header(&headers, "content-type"), "application/json");
    assert!(body.contains("mindstream-server"), "{body}");
    let (status, _, body) = get(&url, "/healthz").await;
    assert_eq!((status, body.as_str()), (200, "ok\n"));
    let (status, headers, body) = get(&url, "/join/some-link").await;
    assert_eq!(status, 200);
    assert!(!body.contains("the app"));
    assert!(header(&headers, "content-security-policy").starts_with("default-src 'none'"));
}

/// The image puts a brotli and a gzip copy beside each text file. A browser
/// that takes one gets it, with the type and caching of the file itself.
#[tokio::test]
async fn compressed_copies_go_to_browsers_that_take_them() {
    let dir = web_build();
    let script = dir.join("_app/immutable/entry/app.abc.js");
    std::fs::write(script.with_extension("js.br"), "script as brotli").unwrap();
    std::fs::write(script.with_extension("js.gz"), "script as gzip").unwrap();
    std::fs::write(dir.join("index.html.br"), "page as brotli").unwrap();
    let url = common::start_server(move |config| config.web_dir = Some(dir));

    let fetch = async |path: &str, accepted: &str| {
        let response = common::http()
            .get(format!("{url}{path}"))
            .header("accept-encoding", accepted)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200, "{path} {accepted}");
        let headers = response.headers().clone();
        assert_eq!(header(&headers, "vary"), "accept-encoding", "{path}");
        let body = response.text().await.unwrap();
        (
            header(&headers, "content-encoding").to_owned(),
            headers,
            body,
        )
    };

    let script = "/_app/immutable/entry/app.abc.js";
    for (accepted, encoding, body) in [
        ("gzip, deflate, br", "br", "script as brotli"),
        ("gzip", "gzip", "script as gzip"),
        ("identity", "", "export {};"),
    ] {
        let (sent, headers, got) = fetch(script, accepted).await;
        assert_eq!(
            (sent.as_str(), got.as_str()),
            (encoding, body),
            "{accepted}"
        );
        assert!(header(&headers, "content-type").contains("javascript"));
        assert_eq!(
            header(&headers, "cache-control"),
            "public, max-age=31536000, immutable"
        );
    }

    // A file without copies goes out as it is.
    let (sent, _, got) = fetch("/service-worker.js", "gzip, br").await;
    assert_eq!((sent.as_str(), got.as_str()), ("", "self;"));

    // The page a client route falls back to, too.
    let (sent, headers, got) = fetch("/notes/some-id", "br").await;
    assert_eq!((sent.as_str(), got.as_str()), ("br", "page as brotli"));
    assert!(header(&headers, "content-type").starts_with("text/html"));
    assert_eq!(header(&headers, "cache-control"), "no-cache");
}

#[tokio::test]
async fn switching_the_app_off_serves_nothing_in_its_place() {
    let dir = web_build();
    let url = common::start_server(move |config| {
        config.web_dir = Some(dir);
        config.web_app = false;
    });
    for path in ["/", "/notes/some-id", "/service-worker.js"] {
        let (status, _, body) = get(&url, path).await;
        assert_eq!(status, 404, "{path}");
        assert!(body.is_empty(), "{path}: {body}");
    }
    let (status, _, _) = get(&url, "/api/v1/mindstream/info/").await;
    assert_eq!(status, 200);
}

#[tokio::test]
async fn a_web_directory_without_the_app_stops_the_server_from_starting() {
    let empty = std::env::temp_dir().join(format!(
        "mindstream-web-test-empty-{}-{}",
        std::process::id(),
        common::unique()
    ));
    std::fs::create_dir_all(&empty).unwrap();
    let misnamed = empty.join("misnamed");
    std::fs::create_dir_all(misnamed.join("index.html")).unwrap();
    for dir in [empty.clone(), misnamed] {
        let mut config = Config::for_tests(common::database_url(), empty.join("blobs"));
        config.web_dir = Some(dir.clone());
        let refusal = AppState::open(config, Role::Serve)
            .await
            .err()
            .unwrap_or_else(|| panic!("started with no app in {}", dir.display()))
            .to_string();
        assert!(refusal.contains("MINDSTREAM_WEB_APP=false"), "{refusal}");
    }
}
