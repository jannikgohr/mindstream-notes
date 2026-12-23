use std::time::Duration;

use reqwest::{header, Client as ReqwestClient, Method};

use crate::error::Result;

use super::client_impl::Response;

/// Names the client to a Mindstream server where the browser keeps its own
/// `User-Agent`.
const DEVICE_HEADER: &str = "mindstream-device";

/// Requests through the browser's `fetch`.
///
/// A browser decides some things the native client sets: it follows
/// redirects, and Chromium keeps its own `User-Agent`.
pub(super) struct Client {
    req_client: ReqwestClient,
    client_name: String,
}

impl Client {
    pub fn new(client_name: &str, space_format: u32) -> Result<Self> {
        let mut headers = header::HeaderMap::new();
        headers.insert(
            crate::mindstream::PROTOCOL_HEADER,
            header::HeaderValue::from(crate::mindstream::PROTOCOL_LEVEL),
        );
        headers.insert(
            crate::mindstream::FORMAT_HEADER,
            header::HeaderValue::from(space_format),
        );
        let req_client = ReqwestClient::builder().default_headers(headers).build()?;
        Ok(Self {
            req_client,
            client_name: client_name.to_string(),
        })
    }

    async fn send(
        &self,
        method: Method,
        url: &str,
        auth_token: Option<&str>,
        body: Option<Vec<u8>>,
    ) -> Result<Response> {
        let mut req = self
            .req_client
            .request(method, url)
            // The native client's default: a server that stops answering
            // must not hold a sync forever.
            .timeout(Duration::from_secs(30))
            .header(header::USER_AGENT, &self.client_name)
            .header(DEVICE_HEADER, &self.client_name)
            .header(header::CONTENT_TYPE, "application/msgpack")
            .header(header::ACCEPT, "application/msgpack");
        if let Some(token) = auth_token {
            req = req.header(header::AUTHORIZATION, format!("Token {}", token));
        }
        if let Some(body) = body {
            req = req.body(body);
        }
        let resp = req.send().await?;
        let status = resp.status().as_u16();
        Ok(Response::new(resp.bytes().await?.to_vec(), status))
    }

    pub async fn get(&self, url: &str, auth_token: Option<&str>) -> Response {
        self.send(Method::GET, url, auth_token, None)
            .await
            .unwrap_or_else(Response::new_err)
    }

    pub async fn post(&self, url: &str, auth_token: Option<&str>, body: Vec<u8>) -> Response {
        self.send(Method::POST, url, auth_token, Some(body))
            .await
            .unwrap_or_else(Response::new_err)
    }

    pub async fn put(&self, url: &str, auth_token: Option<&str>, body: Vec<u8>) -> Response {
        self.send(Method::PUT, url, auth_token, Some(body))
            .await
            .unwrap_or_else(Response::new_err)
    }

    pub async fn patch(&self, url: &str, auth_token: Option<&str>, body: Vec<u8>) -> Response {
        self.send(Method::PATCH, url, auth_token, Some(body))
            .await
            .unwrap_or_else(Response::new_err)
    }

    pub async fn delete(&self, url: &str, auth_token: Option<&str>) -> Response {
        self.send(Method::DELETE, url, auth_token, None)
            .await
            .unwrap_or_else(Response::new_err)
    }
}
