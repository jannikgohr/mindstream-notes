use std::time::Duration;

use reqwest::{
    blocking::{Client as ReqwestClient, RequestBuilder},
    header,
    redirect::Policy,
};

use crate::error::Result;

use super::{client_impl::Response, timeout_for, TIMEOUT};

static APP_USER_AGENT: &str = concat!(env!("CARGO_PKG_NAME"), "/", env!("CARGO_PKG_VERSION"),);

pub(super) struct Client {
    req_client: ReqwestClient,
    space_format: u32,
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
        })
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
        let resp = req.send()?;
        let status = resp.status().as_u16();
        let ret = Response::new(resp.bytes()?.to_vec(), status);
        Ok(ret)
    }

    fn post_inner(&self, url: &str, auth_token: Option<&str>, body: Vec<u8>) -> Result<Response> {
        let req = self
            .prep_client(self.req_client.post(url), auth_token)
            .timeout(timeout_for(body.len()))
            .body(body);
        let resp = req.send()?;
        let status = resp.status().as_u16();
        let ret = Response::new(resp.bytes()?.to_vec(), status);
        Ok(ret)
    }

    fn put_inner(&self, url: &str, auth_token: Option<&str>, body: Vec<u8>) -> Result<Response> {
        let req = self
            .prep_client(self.req_client.put(url), auth_token)
            .timeout(timeout_for(body.len()))
            .body(body);
        let resp = req.send()?;
        let status = resp.status().as_u16();
        let ret = Response::new(resp.bytes()?.to_vec(), status);
        Ok(ret)
    }

    fn patch_inner(&self, url: &str, auth_token: Option<&str>, body: Vec<u8>) -> Result<Response> {
        let req = self
            .prep_client(self.req_client.patch(url), auth_token)
            .timeout(timeout_for(body.len()))
            .body(body);
        let resp = req.send()?;
        let status = resp.status().as_u16();
        let ret = Response::new(resp.bytes()?.to_vec(), status);
        Ok(ret)
    }

    fn delete_inner(&self, url: &str, auth_token: Option<&str>) -> Result<Response> {
        let req = self.prep_client(self.req_client.delete(url), auth_token);
        let resp = req.send()?;
        let status = resp.status().as_u16();
        let ret = Response::new(resp.bytes()?.to_vec(), status);
        Ok(ret)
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
        self.req_client
            .get(url)
            .timeout(timeout)
            .send()
            .and_then(|resp| {
                let status = resp.status().as_u16();
                Ok(Response::new(resp.bytes()?.to_vec(), status))
            })
            .unwrap_or_else(|err| Response::new_err(err.into()))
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
