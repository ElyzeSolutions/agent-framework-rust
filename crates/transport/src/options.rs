//! What a program can say about one call, beside the body: more headers, more parameters of the address, and a limit of time.

use std::fmt;
use std::fmt::Write as _;
use std::time::Duration;

use http::{HeaderMap, HeaderName, HeaderValue};
use serde_json::{Map, Value};

use crate::HeaderNames;

/// Headers for one call. Put them into the values of the run: `Values::new().with(ExtraHeaders(headers))`. They count for each client.
#[derive(Clone, Default)]
pub struct ExtraHeaders(pub HeaderMap);

/// A value can be a credential, so only the names are shown.
impl fmt::Debug for ExtraHeaders {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names = HeaderNames(&self.0);
        f.debug_tuple("ExtraHeaders").field(&names).finish()
    }
}

/// The open options `extra_query`, `extra_headers` and `timeout`. They have the names of the packages for Python.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct CallOptions {
    /// More parameters of the address, for example for a gateway. They are in the order of their names.
    pub query: Vec<(String, String)>,
    /// More headers.
    pub headers: HeaderMap,
    /// The longest silence of the service.
    pub timeout: Option<Duration>,
}

impl CallOptions {
    /// Reads them from the open options of a call. An option with the value `null` counts as absent.
    ///
    /// # Errors
    ///
    /// An option has a wrong form. The text says which one, for the error of the client. It does not repeat a value.
    pub fn read(options: &Map<String, Value>) -> Result<Self, &'static str> {
        let option = |name| options.get(name).filter(|value| !value.is_null());
        Ok(Self {
            query: option("extra_query").map_or_else(|| Ok(Vec::new()), query)?,
            headers: option("extra_headers").map_or_else(|| Ok(HeaderMap::new()), headers)?,
            timeout: option("timeout").map(timeout).transpose()?,
        })
    }
}

/// A value of the query can be a key, so only the names are shown.
impl fmt::Debug for CallOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<_> = self.query.iter().map(|(name, _)| name).collect();
        f.debug_struct("CallOptions")
            .field("query", &names)
            .field("headers", &HeaderNames(&self.headers))
            .field("timeout", &self.timeout)
            .finish()
    }
}

fn query(value: &Value) -> Result<Vec<(String, String)>, &'static str> {
    let refused = "extra_query must be a mapping with texts, numbers or booleans.";
    let fields = value.as_object().ok_or(refused)?;
    let mut query = Vec::new();
    for (name, value) in fields.iter().filter(|(_, value)| !value.is_null()) {
        let value = match value {
            Value::String(text) => text.clone(),
            Value::Number(_) | Value::Bool(_) => value.to_string(),
            _ => return Err(refused),
        };
        query.push((name.clone(), value));
    }
    query.sort_unstable();
    Ok(query)
}

fn headers(value: &Value) -> Result<HeaderMap, &'static str> {
    let fields = value.as_object();
    let fields = fields.ok_or("extra_headers must be a mapping with texts.")?;
    let header = |(name, value): (&String, &Value)| {
        let value = HeaderValue::from_str(value.as_str()?).ok()?;
        Some((HeaderName::try_from(name).ok()?, value))
    };
    let all: Option<_> = fields.iter().map(header).collect();
    all.ok_or("extra_headers has a name or a value that a header cannot have.")
}

fn timeout(value: &Value) -> Result<Duration, &'static str> {
    let time = value.as_f64().map(Duration::try_from_secs_f64);
    let time = time.and_then(Result::ok);
    time.ok_or("timeout must be a number of seconds.")
}

/// Writes a text so that it can be a part of a path or of a query. Only letters, digits and `-_.~` stay as they are.
///
/// ```
/// # use agent_framework_transport::encoded;
/// assert_eq!(encoded("eu.model:0/ü"), "eu.model%3A0%2F%C3%BC");
/// ```
#[must_use]
pub fn encoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            // Writing to a text never fails.
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}
