use std::time::Duration;

use reqwest::{
    blocking::{Client as ReqwestClient, RequestBuilder},
    header::{self, HeaderMap},
    redirect::Policy,
};

use crate::error::Result;

use super::{client_impl::Response, timeout_for, LastDate, Stop, TIMEOUT};

static APP_USER_AGENT: &str = concat!(env!("CARGO_PKG_NAME"), "/", env!("CARGO_PKG_VERSION"),);

pub(super) struct Client {
    req_client: ReqwestClient,
    space_format: u32,
    pub last_date: LastDate,
    stop: Option<Stop>,
}

impl Client {
    pub fn new(client_name: &str, space_format: u32) -> Result<Self> {
        let req_client = ReqwestClient::builder()
            .user_agent(format!("{} {}", client_name, APP_USER_AGENT))
            .redirect(Policy::none())
            .connect_timeout(TIMEOUT)
            .timeout(TIMEOUT)
            .build()?;

        Ok(Self {
            req_client,
            space_format,
            last_date: LastDate::default(),
            stop: None,
        })
    }

    pub fn stopped_by(&self, stop: Stop) -> Self {
        Self {
            req_client: self.req_client.clone(),
            space_format: self.space_format,
            last_date: LastDate::default(),
            stop: Some(stop),
        }
    }

    fn send(&self, req: RequestBuilder) -> Result<(HeaderMap, Response)> {
        let send = move || {
            let resp = req.send()?;
            let headers = resp.headers().clone();
            let status = resp.status().as_u16();
            Ok((headers, Response::new(resp.bytes()?.to_vec(), status)))
        };
        match &self.stop {
            Some(stop) => stop.or_answer(send),
            None => send(),
        }
    }

    fn answer(&self, req: RequestBuilder) -> Result<Response> {
        let (headers, response) = self.send(req)?;
        self.last_date.note(&headers);
        Ok(response)
    }

    fn with_auth_header(
        &self,
        builder: RequestBuilder,
        auth_token: Option<&str>,
    ) -> RequestBuilder {
        match auth_token {
            Some(auth_token) => {
                builder.header(header::AUTHORIZATION, format!("Token {}", auth_token))
            }
            None => builder,
        }
    }

    fn with_base_headers(&self, builder: RequestBuilder) -> RequestBuilder {
        builder
            .header(
                crate::mindstream::PROTOCOL_HEADER,
                crate::mindstream::PROTOCOL_LEVEL,
            )
            .header(crate::mindstream::FORMAT_HEADER, self.space_format)
            .header(header::CONTENT_TYPE, "application/msgpack")
            .header(header::ACCEPT, "application/msgpack")
    }

    fn prep_client(&self, builder: RequestBuilder, auth_token: Option<&str>) -> RequestBuilder {
        self.with_base_headers(self.with_auth_header(builder, auth_token))
    }

    fn get_inner(&self, url: &str, auth_token: Option<&str>) -> Result<Response> {
        let req = self.prep_client(self.req_client.get(url), auth_token);
        self.answer(req)
    }

    fn post_inner(&self, url: &str, auth_token: Option<&str>, body: Vec<u8>) -> Result<Response> {
        let req = self
            .prep_client(self.req_client.post(url), auth_token)
            .timeout(timeout_for(body.len()))
            .body(body);
        self.answer(req)
    }

    fn put_inner(&self, url: &str, auth_token: Option<&str>, body: Vec<u8>) -> Result<Response> {
        let req = self
            .prep_client(self.req_client.put(url), auth_token)
            .timeout(timeout_for(body.len()))
            .body(body);
        self.answer(req)
    }

    fn patch_inner(&self, url: &str, auth_token: Option<&str>, body: Vec<u8>) -> Result<Response> {
        let req = self
            .prep_client(self.req_client.patch(url), auth_token)
            .timeout(timeout_for(body.len()))
            .body(body);
        self.answer(req)
    }

    fn delete_inner(&self, url: &str, auth_token: Option<&str>) -> Result<Response> {
        let req = self.prep_client(self.req_client.delete(url), auth_token);
        self.answer(req)
    }
}

impl Client {
    pub fn get(&self, url: &str, auth_token: Option<&str>) -> Response {
        match self.get_inner(url, auth_token) {
            Ok(resp) => resp,
            Err(err) => Response::new_err(err),
        }
    }

    pub fn get_open(&self, url: &str, timeout: Duration) -> Response {
        self.send(self.req_client.get(url).timeout(timeout))
            .map(|(_, response)| response)
            .unwrap_or_else(Response::new_err)
    }

    pub fn post(&self, url: &str, auth_token: Option<&str>, body: Vec<u8>) -> Response {
        match self.post_inner(url, auth_token, body) {
            Ok(resp) => resp,
            Err(err) => Response::new_err(err),
        }
    }

    pub fn put(&self, url: &str, auth_token: Option<&str>, body: Vec<u8>) -> Response {
        match self.put_inner(url, auth_token, body) {
            Ok(resp) => resp,
            Err(err) => Response::new_err(err),
        }
    }

    pub fn patch(&self, url: &str, auth_token: Option<&str>, body: Vec<u8>) -> Response {
        match self.patch_inner(url, auth_token, body) {
            Ok(resp) => resp,
            Err(err) => Response::new_err(err),
        }
    }

    pub fn delete(&self, url: &str, auth_token: Option<&str>) -> Response {
        match self.delete_inner(url, auth_token) {
            Ok(resp) => resp,
            Err(err) => Response::new_err(err),
        }
    }
}
