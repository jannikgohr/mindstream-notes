use serde::Deserialize;

use crate::error::{Conflict, Error, Result};

impl From<reqwest::Error> for Error {
    fn from(err: reqwest::Error) -> Error {
        if err.is_builder() || err.is_redirect() {
            Error::Generic(err.to_string())
        } else {
            Error::Connection(err.to_string())
        }
    }
}

/// A network response as returned from the HTTP client
#[derive(Clone)]
pub struct Response {
    bytes: Vec<u8>,
    status: u16,
    err: Option<Error>,
}

impl Response {
    /// Creates a new valid response object
    ///
    /// # Arguments:
    /// * `bytes` - the raw resposne body
    /// * `status` - the response status code
    pub fn new(bytes: Vec<u8>, status: u16) -> Self {
        Self {
            bytes,
            status,
            err: None,
        }
    }

    /// Creates a new error response object
    ///
    /// # Arguments:
    /// * `err` - the associated [`Error`]
    pub fn new_err(err: Error) -> Self {
        Self {
            bytes: vec![],
            status: 0,
            err: Some(err),
        }
    }

    /// Get the response body as bytes
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Get the response status code
    pub fn status(&self) -> u16 {
        self.status
    }

    /// Returns [`Ok`] for valid responses and an [`Error`] object on error
    pub fn error_for_status(&self) -> Result<()> {
        if self.status >= 200 && self.status < 300 {
            return Ok(());
        }

        #[derive(Deserialize)]
        struct ErrorResponse<'a> {
            pub code: Option<&'a str>,
            pub detail: Option<&'a str>,
        }

        let content: ErrorResponse = rmp_serde::from_slice(self.bytes()).unwrap_or(ErrorResponse {
            code: None,
            detail: None,
        });

        Err(match self.status {
            // These say the collection is gone, the session is over, or the
            // write lost a race, so only the server's own answer may say
            // them. It always has a code. A proxy's has none, and falls
            // through to `Http`.
            401 if content.code.is_some() => {
                Error::Unauthorized(content.detail.unwrap_or("Unauthorized").to_string())
            }
            403 if content.code.is_some() => {
                Error::PermissionDenied(content.detail.unwrap_or("PermissionDenied").to_string())
            }
            404 if content.code.is_some() => {
                Error::NotFound(content.detail.unwrap_or("NotFound").to_string())
            }
            409 if content.code.is_some() => Error::Conflict(Conflict {
                detail: content.detail.unwrap_or("Conflict").to_string(),
                items: self.conflicting_items(),
            }),
            502..=504 => Error::TemporaryServerError(
                content
                    .detail
                    .unwrap_or("Temporary server error")
                    .to_string(),
            ),
            500..=501 | 505..=599 => {
                Error::ServerError(content.detail.unwrap_or("Server error").to_string())
            }
            // A Mindstream server answers 402 when a write would go over a
            // limit of the plan that pays for the collection. The code says
            // which limit, and a client tells its user, so it is kept as it
            // came. An Etebase server never answers 402. It answers 413 with
            // a code when an answer would not fit and the client should ask
            // for less, and a client has to be able to tell that too. 426
            // says which side has to be updated: this app, or the server.
            402 | 413 | 426 if content.code.is_some() => {
                let code = content.code.unwrap_or_default();
                Error::Refused {
                    status: self.status,
                    code: code.to_string(),
                    detail: content.detail.unwrap_or(code).to_string(),
                }
            }
            413 => Error::TooLarge(format!(
                "HTTP error 413! Detail: '{}'",
                content.detail.unwrap_or("null")
            )),
            status => Error::Http(format!(
                "HTTP error {}! Code: '{}'. Detail: '{}'",
                status,
                content.code.unwrap_or("null"),
                content.detail.unwrap_or("null")
            )),
        })
    }

    /// The items a conflict answer names as changed since the request read
    /// them. Read apart from the rest, so that a server that words them
    /// otherwise still gives a conflict, one that names none.
    fn conflicting_items(&self) -> Vec<String> {
        #[derive(Deserialize)]
        struct Field {
            field: Option<String>,
            code: Option<String>,
        }
        #[derive(Deserialize)]
        struct Named {
            errors: Option<Vec<Field>>,
        }
        rmp_serde::from_slice::<Named>(self.bytes())
            .ok()
            .and_then(|named| named.errors)
            .into_iter()
            .flatten()
            .filter(|e| e.code.as_deref() == Some("wrong_etag"))
            .filter_map(|e| e.field)
            .collect()
    }

    /// Converts the object to a [`Result`]
    pub fn into_result(self) -> Result<Self> {
        match self.err {
            Some(err) => Err(err),
            None => Ok(self),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_status_without_the_servers_code_is_not_its_answer() {
        #[derive(serde::Serialize)]
        struct Body<'a> {
            code: &'a str,
            detail: &'a str,
        }
        let gone = rmp_serde::to_vec_named(&Body {
            code: "does_not_exist",
            detail: "Collection matching query does not exist.",
        })
        .unwrap();
        assert_eq!(
            Response::new(gone, 404).error_for_status(),
            Err(Error::NotFound(
                "Collection matching query does not exist.".to_string()
            ))
        );
        // A proxy in front of the server, refusing in its own words or
        // sending the client elsewhere, which it never follows.
        for status in [302, 401, 403, 404, 409] {
            let bare = Response::new(b"<html>Forbidden</html>".to_vec(), status)
                .error_for_status()
                .unwrap_err();
            assert!(matches!(bare, Error::Http(_)), "{status}: {bare:?}");
        }
        // A proxy's own limit on a request body, nginx's 1 MiB by default.
        let bare = Response::new(b"<html>413</html>".to_vec(), 413)
            .error_for_status()
            .unwrap_err();
        assert!(matches!(bare, Error::TooLarge(_)), "{bare:?}");
    }

    #[test]
    fn a_conflict_keeps_the_items_the_server_named() {
        #[derive(serde::Serialize)]
        struct Field<'a> {
            field: &'a str,
            code: &'a str,
            detail: &'a str,
        }
        #[derive(serde::Serialize)]
        struct Body<'a> {
            code: &'a str,
            detail: &'a str,
            errors: Option<Vec<Field<'a>>>,
        }
        let answer = |errors| {
            let body = Body {
                code: "item_failed",
                detail: "Items failed to validate",
                errors,
            };
            Response::new(rmp_serde::to_vec_named(&body).unwrap(), 409).error_for_status()
        };
        let field = |field, code| Field {
            field,
            code,
            detail: "Wrong etag",
        };
        let Err(Error::Conflict(named)) =
            answer(Some(vec![field("a", "wrong_etag"), field("b", "other")]))
        else {
            panic!("not a conflict");
        };
        assert_eq!(named.items, ["a"]);
        assert_eq!(named.to_string(), "Items failed to validate (a)");
        let Err(Error::Conflict(unnamed)) = answer(None) else {
            panic!("not a conflict");
        };
        assert!(unnamed.items.is_empty());

        #[derive(serde::Serialize)]
        struct Foreign<'a> {
            code: &'a str,
            detail: &'a str,
            errors: &'a str,
        }
        let foreign = Foreign {
            code: "item_failed",
            detail: "Items failed to validate",
            errors: "worded otherwise",
        };
        let answer = Response::new(rmp_serde::to_vec_named(&foreign).unwrap(), 409);
        let Err(Error::Conflict(unnamed)) = answer.error_for_status() else {
            panic!("not a conflict");
        };
        assert!(unnamed.items.is_empty());
    }
}
