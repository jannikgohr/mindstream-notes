//! The local API as a program with a token uses it.

use std::time::Duration;

use reqwest::Url;
use serde_json::Value;

use super::endpoint;
use crate::error::{AppError, AppResult};

pub struct Client {
    http: reqwest::Client,
    port: u16,
    token: String,
}

impl Client {
    pub fn new(port: u16, token: String) -> AppResult<Self> {
        Ok(Self {
            http: endpoint::client()?,
            port,
            token,
        })
    }

    /// `path` is one that [`path`] made.
    pub async fn ask(&self, method: &str, path: &str, body: &Value) -> AppResult<Value> {
        let method = reqwest::Method::from_bytes(method.as_bytes())
            .map_err(|err| AppError::InvalidArg(err.to_string()))?;
        let url = format!("http://127.0.0.1:{}{path}", self.port);
        let mut call = self
            .http
            .request(method, url)
            .timeout(Duration::from_secs(60))
            .bearer_auth(&self.token);
        if !body.is_null() {
            call = call.json(body);
        }
        endpoint::answer(call).await
    }
}

/// The path of a call, with what is in the segments and the query escaped.
pub fn path(segments: &[&str], query: &[(&str, String)]) -> String {
    let mut url = Url::parse("http://127.0.0.1/v1").expect("a fixed address");
    if let Ok(mut all) = url.path_segments_mut() {
        all.extend(segments);
    }
    if !query.is_empty() {
        url.query_pairs_mut().extend_pairs(query);
    }
    match url.query() {
        Some(query) => format!("{}?{query}", url.path()),
        None => url.path().into(),
    }
}
