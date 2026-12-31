use std::error::Error;
use std::fmt;
use std::time::Duration;

use bytes::Bytes;
use http::{HeaderMap, StatusCode};

/// The service answered with an error. A client puts it into the chain of causes of its own error, so a program can read the status.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct ServiceError {
    /// The status. `None` when the error came inside of an answer and named none.
    pub status: Option<StatusCode>,
    /// The code of the service, for example `RESOURCE_EXHAUSTED`.
    pub code: Option<String>,
    /// The text of the service.
    pub message: Option<String>,
    /// The field of the request that the error is about.
    pub param: Option<String>,
    /// The headers of the answer.
    pub headers: HeaderMap,
    /// The body as the service sent it. When only a part of it is the error, a client can keep only this part.
    pub body: Bytes,
    request_id: Option<String>,
    /// How the text starts when there is no status.
    start: Option<&'static str>,
}

/// A page of a gateway is too long for a message. [`ServiceError::body`] has all of it.
const LONGEST_TEXT: usize = 500;

impl ServiceError {
    /// The error of an answer with this status. The client adds the code and the message that it finds in the body.
    pub fn new(
        status: impl Into<Option<StatusCode>>,
        headers: HeaderMap,
        body: impl Into<Bytes>,
    ) -> Self {
        Self {
            status: status.into(),
            headers,
            body: body.into(),
            ..Self::default()
        }
    }

    /// Sets the code of the service. An empty text sets nothing.
    #[must_use]
    pub fn with_code(mut self, code: Option<String>) -> Self {
        self.code = code.filter(|code| !code.is_empty());
        self
    }

    /// Sets the text of the service. Without one, the start of the body counts when it is a plain text.
    #[must_use]
    pub fn with_message(mut self, message: Option<String>) -> Self {
        let message = message.filter(|text| !text.is_empty());
        self.message = message.or_else(|| {
            let text = std::str::from_utf8(&self.body).ok()?.trim();
            // An object without a known text can repeat a part of the request.
            let is_plain = !text.is_empty() && !text.starts_with(['{', '[']);
            is_plain.then(|| shortened(text))
        });
        self
    }

    /// Sets the field of the request that the error is about.
    #[must_use]
    pub fn with_param(mut self, param: Option<String>) -> Self {
        self.param = param;
        self
    }

    /// Sets the id of the request, when the service says it outside of the usual headers. It wins over them.
    #[must_use]
    pub fn with_request_id(mut self, id: Option<String>) -> Self {
        self.request_id = id.filter(|id| !id.is_empty());
        self
    }

    /// Says how the text of the error starts when there is no status, for example `OpenAI streaming error`.
    #[must_use]
    pub fn with_start(mut self, start: &'static str) -> Self {
        self.start = Some(start);
        self
    }

    /// How long the service wants the caller to wait.
    #[must_use]
    pub fn retry_after(&self) -> Option<Duration> {
        let number = |name| self.header(name)?.parse::<f64>().ok();
        let seconds = number("retry-after-ms").map(|ms| ms / 1000.0);
        Duration::try_from_secs_f64(seconds.or_else(|| number("retry-after"))?).ok()
    }

    /// The id of the request in the logs of the service.
    #[must_use]
    pub fn request_id(&self) -> Option<&str> {
        let own = self.request_id.as_deref();
        own.or_else(|| request_id(&self.headers))
    }

    fn header(&self, name: &str) -> Option<&str> {
        header_text(&self.headers, name)
    }
}

/// The id of a request in the logs of a service. Each service and each gateway has another header for it.
#[must_use]
pub fn request_id(headers: &HeaderMap) -> Option<&str> {
    let names = [
        "x-request-id",
        "apim-request-id",
        "x-ms-request-id",
        "request-id",
        "x-amzn-requestid",
        "x-correlation-id",
    ];
    names
        .into_iter()
        .find_map(|name| header_text(headers, name))
}

/// The text of a header. An empty one counts as none.
#[must_use]
pub fn header_text<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let value = headers.get(name)?.to_str().ok()?.trim();
    Some(value).filter(|value| !value.is_empty())
}

fn shortened(text: &str) -> String {
    match text.char_indices().nth(LONGEST_TEXT) {
        Some((end, _)) => format!("{}...", text.get(..end).unwrap_or_default()),
        None => text.to_owned(),
    }
}

impl fmt::Display for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.status {
            Some(status) => write!(f, "HTTP {}", status.as_u16())?,
            None => f.write_str(self.start.unwrap_or("the service sent an error"))?,
        }
        if let Some(code) = &self.code {
            write!(f, ": {code}")?;
        }
        if let Some(message) = &self.message {
            write!(f, ": {message}")?;
        }
        if let Some(param) = &self.param {
            write!(f, " (parameter: {param})")?;
        }
        Ok(())
    }
}

impl fmt::Debug for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // A header can hold a cookie, and the body can repeat a part of the request.
        f.debug_struct("ServiceError")
            .field("status", &self.status)
            .field("code", &self.code)
            .field("message", &self.message)
            .field("param", &self.param)
            .finish_non_exhaustive()
    }
}

impl Error for ServiceError {}
