//! What a log may always say about the refusal of a service.

use std::fmt;

/// The longest code or id. A longer one is no code and no id.
const LONGEST: usize = 128;

/// The status, the code and the id of the request of a service that refused something.
///
/// A client adds it to its error with [`Error::with_detail`](crate::Error::with_detail). The log then has these facts also when it may
/// not have the text of the error. So a code or an id counts only when it looks like one: letters, digits, `-` and `_`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServiceFacts {
    status: Option<u16>,
    code: Option<String>,
    request_id: Option<String>,
}

impl ServiceFacts {
    /// Facts with the HTTP status, when there is one.
    pub fn new(status: impl Into<Option<u16>>) -> Self {
        Self {
            status: status.into(),
            ..Self::default()
        }
    }

    /// Adds the code of the service, for example `rate_limit_exceeded`. A text that is no code is left out.
    #[must_use]
    pub fn with_code(mut self, code: Option<&str>) -> Self {
        self.code = code.and_then(token);
        self
    }

    /// Adds the id of the request in the logs of the service. A text that is no id is left out.
    #[must_use]
    pub fn with_request_id(mut self, id: Option<&str>) -> Self {
        self.request_id = id.and_then(token);
        self
    }

    /// The HTTP status.
    #[must_use]
    pub const fn status(&self) -> Option<u16> {
        self.status
    }

    /// The code of the service.
    #[must_use]
    pub fn code(&self) -> Option<&str> {
        self.code.as_deref()
    }

    /// The id of the request.
    #[must_use]
    pub fn request_id(&self) -> Option<&str> {
        self.request_id.as_deref()
    }
}

/// The text, when it can only be a code or an id. A sentence of a service can repeat what a person wrote.
fn token(text: &str) -> Option<String> {
    let is_known = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_');
    let is_token = !text.is_empty() && text.len() <= LONGEST && text.bytes().all(is_known);
    is_token.then(|| text.to_owned())
}

/// For example `status 429, code rate_limit_exceeded, request req_7`. Nothing when there are no facts.
impl fmt::Display for ServiceFacts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let status = self.status.map(|status| format!("status {status}"));
        let code = self.code.as_ref().map(|code| format!("code {code}"));
        let id = self.request_id.as_ref().map(|id| format!("request {id}"));
        let facts: Vec<_> = [status, code, id].into_iter().flatten().collect();
        f.write_str(&facts.join(", "))
    }
}
