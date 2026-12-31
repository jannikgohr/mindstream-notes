//! What the app asks of a sync server before it talks to it: an address it
//! may use, and a protocol level it speaks.

use std::net::{IpAddr, Ipv4Addr};

use serde::{Deserialize, Serialize};
use url::Url;

use crate::error::{AppError, AppResult};

/// The server could not be asked at all.
pub const REASON_UNREACHABLE: &str = "unreachable";
/// The address answers, and not the way this app's server does.
pub const REASON_NOT_A_SERVER: &str = "not_a_mindstream_server";
/// The address is none: it does not parse.
pub const REASON_NOT_AN_ADDRESS: &str = "not_a_server_address";
/// The server answered with a status it did not mean to send: a proxy in
/// front of it, or its own failure.
pub const REASON_SERVER_FAILED: &str = "server_failed";
/// A request body past the server's limit, or a proxy's in front of it.
/// Not a plan's limit, which the server names `item_too_large`.
pub const REASON_TOO_LARGE_FOR_SERVER: &str = "too_large_for_server";
pub const REASON_SERVER_TOO_OLD: &str = "server_protocol_too_old";
pub const REASON_SERVER_TOO_NEW: &str = "server_protocol_too_new";

/// A client for the server at `server_url`, which `client_name` names this
/// device to, for spaces of the format this app writes.
pub fn client_for(server_url: &str, client_name: &str) -> AppResult<etebase::Client> {
    parse_server_url(server_url)?;
    etebase::Client::new_with_format(client_name, server_url, crate::sync::format::SPACE_FORMAT)
        .map_err(|e| AppError::InvalidArg(format!("etebase client: {e}")))
}

/// Compatibility is determined by the protocol, independently of release versions.
/// See PROTOCOL_LEVEL in backend/server/src/lib.rs.
pub const SUPPORTED_PROTOCOL: u32 = 2;

/// Parse a sync server address. Plain http is only for a server on this
/// device or a private network: anywhere else the login exchange and the
/// session token would cross the internet readable by anyone on the path.
/// Requests to the server never follow redirects, like the Etebase client,
/// so a server cannot send them on to a plain http address.
pub fn parse_server_url(server_url: &str) -> AppResult<Url> {
    let url = Url::parse(server_url).map_err(|e| AppError::Refused {
        reason: REASON_NOT_AN_ADDRESS,
        message: format!("server URL: {e}"),
    })?;
    match url.scheme() {
        "https" => Ok(url),
        "http" if url.host_str().is_some_and(is_local_host) => Ok(url),
        "http" => Err(AppError::InvalidArg(
            "server URL must use https:// unless the server is on this device or a private network"
                .into(),
        )),
        _ => Err(AppError::InvalidArg(
            "server URL must use http:// or https://".into(),
        )),
    }
}

fn is_local_host(host: &str) -> bool {
    // A full name may end in a dot: `nas.local.` is `nas.local`.
    let host = host.strip_suffix('.').unwrap_or(host);
    if host == "localhost"
        || [".localhost", ".local", ".lan"]
            .iter()
            .any(|suffix| host.ends_with(suffix))
    {
        return true;
    }
    let is_local_v4 = |ip: Ipv4Addr| {
        let [a, b, ..] = ip.octets();
        // 100.64.0.0/10 is shared address space, where Tailscale and other
        // mesh VPNs number their peers.
        ip.is_loopback() || ip.is_private() || ip.is_link_local() || (a == 100 && b & 0xc0 == 64)
    };
    match host.trim_start_matches('[').trim_end_matches(']').parse() {
        Ok(IpAddr::V4(ip)) => is_local_v4(ip),
        Ok(IpAddr::V6(ip)) => {
            ip.is_loopback()
                || ip.is_unique_local()
                || ip.is_unicast_link_local()
                || ip.to_ipv4_mapped().is_some_and(is_local_v4)
        }
        Err(_) => false,
    }
}

pub fn health_url(server_url: &str) -> AppResult<Url> {
    let mut url = parse_server_url(server_url)?;
    url.set_query(None);
    url.set_fragment(None);
    if !url.path().ends_with('/') {
        let path = format!("{}/", url.path());
        url.set_path(&path);
    }
    url.join("healthz")
        .map_err(|e| AppError::InvalidArg(format!("health URL: {e}")))
}

/// What a server says about itself before anyone signs in.
#[derive(Serialize, Deserialize, Debug, PartialEq, Eq)]
pub struct ServerInfo {
    /// "open", "invite" or "closed": who may create an account.
    pub signup: String,
    pub protocol: u32,
    pub version: String,
}

pub fn info_url(server_url: &str) -> AppResult<Url> {
    let mut url = parse_server_url(server_url)?;
    url.set_query(None);
    url.set_fragment(None);
    if !url.path().ends_with('/') {
        let path = format!("{}/", url.path());
        url.set_path(&path);
    }
    url.join("api/v1/mindstream/info/")
        .map_err(|e| AppError::InvalidArg(format!("info URL: {e}")))
}

pub fn parse_server_info(status: u16, body: &[u8]) -> AppResult<ServerInfo> {
    let not_a_server = || AppError::Refused {
        reason: REASON_NOT_A_SERVER,
        message: "this is not a Mindstream sync server".into(),
    };
    if !(200..300).contains(&status) {
        return Err(not_a_server());
    }
    #[derive(Deserialize)]
    struct Response {
        server: String,
        #[serde(flatten)]
        info: ServerInfo,
    }
    let response: Response = serde_json::from_slice(body).map_err(|_| not_a_server())?;
    if response.server != "mindstream-server" || response.info.version.trim().is_empty() {
        return Err(not_a_server());
    }
    let info = response.info;
    if info.protocol != SUPPORTED_PROTOCOL {
        let reason = if info.protocol > SUPPORTED_PROTOCOL {
            REASON_SERVER_TOO_NEW
        } else {
            REASON_SERVER_TOO_OLD
        };
        return Err(AppError::Refused {
            reason,
            message: format!(
                "server {} uses protocol {}; this app supports protocol {}",
                info.version, info.protocol, SUPPORTED_PROTOCOL
            ),
        });
    }
    Ok(info)
}

/// Read and validate the server identity and protocol for both URL checks and signup.
pub async fn fetch_server_info(
    client: &reqwest::Client,
    server_url: &str,
) -> AppResult<ServerInfo> {
    let url = info_url(server_url)?;
    let unreachable = |e: reqwest::Error| AppError::Refused {
        reason: REASON_UNREACHABLE,
        message: format!("server info: {e}"),
    };
    let response = client.get(url).send().await.map_err(unreachable)?;
    let status = response.status().as_u16();
    let body = response.bytes().await.map_err(unreachable)?;
    parse_server_info(status, &body)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reason_of(err: AppError) -> Option<&'static str> {
        match err {
            AppError::Refused { reason, .. } => Some(reason),
            _ => None,
        }
    }

    #[test]
    fn info_address_sits_under_the_servers_own() {
        let at = |base: &str| info_url(base).unwrap().to_string();
        assert_eq!(
            at("https://notes.example.com"),
            "https://notes.example.com/api/v1/mindstream/info/"
        );
        assert_eq!(
            at("https://example.com/notes?x=1#y"),
            "https://example.com/notes/api/v1/mindstream/info/"
        );
        assert!(info_url("ftp://example.com").is_err());
        for nonsense in [
            "not a url",
            "https://not%20an%20address",
            "https://xn--a.example",
        ] {
            assert!(
                matches!(info_url(nonsense), Err(AppError::Refused { reason, .. }) if reason == REASON_NOT_AN_ADDRESS),
                "{nonsense}"
            );
        }
    }

    #[test]
    fn server_info_is_read_and_anything_else_is_not_a_server() {
        let body =
            br#"{"server":"mindstream-server","version":"0.1.0","protocol":2,"signup":"invite"}"#;
        assert_eq!(
            parse_server_info(200, body).unwrap(),
            ServerInfo {
                signup: "invite".into(),
                protocol: 2,
                version: "0.1.0".into(),
            }
        );
        let not = |status, body: &[u8]| reason_of(parse_server_info(status, body).unwrap_err());
        assert_eq!(not(404, b"Not found"), Some(REASON_NOT_A_SERVER));
        assert_eq!(not(200, b"<html>hello</html>"), Some(REASON_NOT_A_SERVER));
        for body in [
            br#"{"version":"0.1.0","protocol":1,"signup":"open"}"#.as_slice(),
            br#"{"server":"other","version":"0.1.0","protocol":1,"signup":"open"}"#,
            br#"{"server":"mindstream-server","version":"","protocol":1,"signup":"open"}"#,
            br#"{"server":"mindstream-server","version":"0.1.0","signup":"open"}"#,
            br#"{"server":"mindstream-server","version":"0.1.0","protocol":"1","signup":"open"}"#,
        ] {
            assert_eq!(not(200, body), Some(REASON_NOT_A_SERVER));
        }
    }

    #[test]
    fn compatibility_depends_on_protocol_not_release_version() {
        for version in ["0.1.0", "0.2.0", "2.0.0"] {
            let body = format!(
                r#"{{"server":"mindstream-server","version":"{version}","protocol":2,"signup":"open"}}"#
            );
            assert!(parse_server_info(200, body.as_bytes()).is_ok());
        }
        for (protocol, reason) in [
            (1, "server_protocol_too_old"),
            (3, "server_protocol_too_new"),
        ] {
            let body = format!(
                r#"{{"server":"mindstream-server","version":"0.1.0","protocol":{protocol},"signup":"open"}}"#
            );
            let err = parse_server_info(200, body.as_bytes()).unwrap_err();
            assert!(err.to_string().contains(&format!("protocol {protocol}")));
            assert_eq!(reason_of(err), Some(reason));
        }
    }
}
