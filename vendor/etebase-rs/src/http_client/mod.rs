use maybe_async::maybe_async;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use url::Url;

use crate::{error::Error, online_managers::Authenticator};

use super::error::Result;

mod client_impl;
#[cfg(target_arch = "wasm32")]
mod fetch_client;
#[cfg(not(target_arch = "wasm32"))]
mod reqwest_client;
#[cfg(not(target_arch = "wasm32"))]
mod stop;

pub use client_impl::Response;
#[cfg(not(target_arch = "wasm32"))]
pub use stop::Stop;

#[cfg(target_arch = "wasm32")]
use fetch_client::Client as ReqwestImpl;
#[cfg(not(target_arch = "wasm32"))]
use reqwest_client::Client as ReqwestImpl;

/// How long a request without a body may take, the answer included. A server
/// that stops answering must not hold a sync forever.
const TIMEOUT: Duration = Duration::from_secs(30);

/// The slowest upload that is waited for, in bytes a second.
const SLOWEST_UPLOAD: usize = 64 * 1024;

/// [`TIMEOUT`], and the time a body of `bytes` takes at [`SLOWEST_UPLOAD`].
/// Without it, an attachment that takes longer than that to send could never
/// be uploaded.
fn timeout_for(bytes: usize) -> Duration {
    TIMEOUT + Duration::from_secs((bytes / SLOWEST_UPLOAD) as u64)
}

/// The `Date` of the newest answer.
#[derive(Default)]
struct LastDate(Mutex<Option<String>>);

impl LastDate {
    fn note(&self, headers: &reqwest::header::HeaderMap) {
        let date = headers
            .get(reqwest::header::DATE)
            .and_then(|date| date.to_str().ok())
            .map(str::to_owned);
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = date;
    }
}

/// The network client to use to interact with the Etebase server
///
/// This is in charge of actually connecting to the server and making network requests,
/// through the `reqwest` crate: its blocking client natively, and `fetch` in a browser, where
/// every request is async.
#[derive(Clone)]
pub struct Client {
    auth_token: Option<String>,
    pub(crate) api_base: Url,
    imp: Arc<ReqwestImpl>,
}

impl Client {
    fn normalize_url(server_url: &str) -> Result<Url> {
        let mut ret = Url::parse(server_url)?;

        if !["http", "https"].contains(&ret.scheme()) {
            return Err(Error::UrlParse(format!(
                "Invalid server URL scheme, expected http or https: {}",
                ret.scheme()
            )));
        }

        if !ret.path().ends_with('/') {
            ret.path_segments_mut().unwrap().push("");
        }
        Ok(ret)
    }

    /// Creates a new client object for the server located at `server_url`.
    ///
    /// The `client_name` will be used to populate the `User-Agent` header in all requests
    /// to the server.
    ///
    /// # Examples
    ///
    /// ```
    /// use etebase::Client;
    ///
    /// // For an application called "FancyClient"
    /// let my_client = Client::new("FancyClient", "https://myhost.example");
    /// ```
    pub fn new(client_name: &str, server_url: &str) -> Result<Self> {
        Self::new_with_format(client_name, server_url, 1)
    }

    /// Like [`new`](Self::new), for a client that reads and writes spaces of
    /// `space_format` on a Mindstream server. See
    /// [`Collection::format`](crate::Collection::format).
    pub fn new_with_format(client_name: &str, server_url: &str, space_format: u32) -> Result<Self> {
        let imp = ReqwestImpl::new(client_name, space_format)?;
        Ok(Self {
            api_base: Self::normalize_url(server_url)?,
            auth_token: None,
            imp: Arc::new(imp),
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn stopped_by(&self, stop: Stop) -> Self {
        Self {
            auth_token: self.auth_token.clone(),
            api_base: self.api_base.clone(),
            imp: Arc::new(self.imp.stopped_by(stop)),
        }
    }

    /// Checks whether the [`Client`] is pointing to a valid Etebase server.
    ///
    /// # Examples
    ///
    /// ```
    /// use etebase::Client;
    ///
    /// let invalid_client = Client::new("ExampleClient", "https://example.com").unwrap();
    /// assert!(!invalid_client.is_server_valid().unwrap());
    ///
    /// let valid_client = Client::new("ExampleClient", "https://api.etebase.com/").unwrap();
    /// assert!(valid_client.is_server_valid().unwrap());
    /// ```
    #[maybe_async]
    pub async fn is_server_valid(&self) -> Result<bool> {
        Authenticator::new(self).is_etebase_server().await
    }

    pub(crate) fn set_token(&mut self, token: Option<&str>) {
        self.auth_token = token.map(str::to_string)
    }

    pub(crate) fn token(&self) -> Option<&str> {
        self.auth_token.as_deref()
    }

    /// Set the server url associated with this client
    ///
    /// # Examples
    ///
    /// ```
    /// use etebase::Client;
    ///
    /// let mut client = Client::new("ExampleClient", "https://invalid.example").unwrap();
    /// client.set_server_url("https://another.example");
    ///
    /// assert_eq!(client.server_url().to_string(), "https://another.example/");
    /// ```
    pub fn set_server_url(&mut self, server_url: &str) -> Result<()> {
        self.api_base = Self::normalize_url(server_url)?;

        Ok(())
    }

    /// Return the server url associated with this client
    ///
    /// # Examples
    ///
    /// ```
    /// use etebase::Client;
    ///
    /// let client = Client::new("ExampleClient", "https://invalid.example").unwrap();
    ///
    /// assert_eq!(client.server_url().to_string(), "https://invalid.example/");
    /// ```
    pub fn server_url(&self) -> &Url {
        &self.api_base
    }

    /// See [`Account::server_date`](crate::Account::server_date).
    pub(crate) fn server_date(&self) -> Option<String> {
        let date = &self.imp.last_date.0;
        date.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    #[maybe_async]
    pub(crate) async fn get(&self, url: &str) -> Result<Response> {
        self.imp
            .get(url, self.auth_token.as_deref())
            .await
            .into_result()
    }

    /// Ask what a server tells anyone, within `timeout`. The request names no
    /// token and no protocol level: a server on another level answers one
    /// that names it with a refusal.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn get_open(&self, url: &str, timeout: Duration) -> Result<Response> {
        self.imp.get_open(url, timeout).into_result()
    }

    #[maybe_async]
    pub(crate) async fn post(&self, url: &str, body: Vec<u8>) -> Result<Response> {
        self.imp
            .post(url, self.auth_token.as_deref(), body)
            .await
            .into_result()
    }

    #[maybe_async]
    pub(crate) async fn put(&self, url: &str, body: Vec<u8>) -> Result<Response> {
        self.imp
            .put(url, self.auth_token.as_deref(), body)
            .await
            .into_result()
    }

    #[maybe_async]
    pub(crate) async fn patch(&self, url: &str, body: Vec<u8>) -> Result<Response> {
        self.imp
            .patch(url, self.auth_token.as_deref(), body)
            .await
            .into_result()
    }

    #[maybe_async]
    pub(crate) async fn delete(&self, url: &str) -> Result<Response> {
        self.imp
            .delete(url, self.auth_token.as_deref())
            .await
            .into_result()
    }
}
