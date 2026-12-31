//! Talks to Mem0.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::Values;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Message, Result};
use agent_framework_transport::{Transport, TransportRequest, TransportResponse};
use http::header::CONTENT_TYPE;
use http::{HeaderValue, Method, StatusCode};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::{Value, json};

use crate::scope::check_filters;
use crate::{Memory, MemoryScope};

/// The address of the platform of Mem0.
pub const PLATFORM_ADDRESS: &str = "https://api.mem0.ai";
/// The most bytes of an answer.
const LONGEST_ANSWER: usize = 16 * 1024 * 1024;
const ID: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// Which Mem0 answers. Both have other paths and other bodies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Mem0Service {
    /// The platform of Mem0.
    Platform,
    /// The open source server that you run yourself. It knows no applications.
    SelfHosted,
}

/// Talks to Mem0. A copy uses the same connections, and they close with the last copy.
#[derive(Clone)]
pub struct Mem0Client {
    transport: Arc<dyn Transport>,
    service: Mem0Service,
}

impl Mem0Client {
    /// Sends with a transport of your program. Its address is the root of the service, and it adds the credential.
    pub fn new(transport: impl Transport + 'static, service: Mem0Service) -> Self {
        Self {
            transport: Arc::new(transport),
            service,
        }
    }

    /// Which Mem0 answers.
    #[must_use]
    pub fn service(&self) -> Mem0Service {
        self.service
    }

    /// Looks for memories that fit a text and all filters, see [`MemoryScope::filters`].
    ///
    /// # Errors
    ///
    /// The text or the filters are empty, or the service did not answer as it should.
    pub async fn search(
        &self,
        query: &str,
        filters: &JsonMap,
        values: &Values,
    ) -> Result<Vec<Memory>> {
        check_filters(self.service, filters)?;
        let query = query.trim();
        if query.is_empty() {
            let text = "The text of a search in Mem0 is empty.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        let path = match self.service {
            Mem0Service::Platform => "v3/memories/search/",
            Mem0Service::SelfHosted => "search",
        };
        let body = json!({"query": query, "filters": filters});
        let answer = self.send(Method::POST, path.to_owned(), Some(&body), values);
        let bytes = answer.await?.body.read(LONGEST_ANSWER).await;
        let bytes =
            bytes.map_err(|error| failed("The answer of Mem0 broke off.").with_source(error))?;
        // The error of the parser names only a place, and no text of the answer.
        let answer: Value = serde_json::from_slice(&bytes)
            .map_err(|error| failed("The answer of Mem0 is not JSON.").with_source(error))?;
        Ok(Memory::read_all(answer).unwrap_or_else(|| {
            tracing::warn!("unexpected form of a search answer of Mem0");
            Vec::new()
        }))
    }

    /// Lets Mem0 learn from messages. Only the text of each message goes there.
    ///
    /// # Errors
    ///
    /// The scope does not fit, or the service refused the messages.
    pub async fn add(
        &self,
        messages: &[Message],
        scope: &MemoryScope,
        values: &Values,
    ) -> Result<()> {
        let ids = scope.filters();
        check_filters(self.service, &ids)?;
        let messages: Vec<_> = messages
            .iter()
            .map(|message| json!({"role": message.role.as_str(), "content": message.text()}))
            .collect();
        let (path, body) = match self.service {
            Mem0Service::Platform => {
                let body = json!({"messages": messages, "filters": ids});
                ("v3/memories/add/", body)
            }
            Mem0Service::SelfHosted => {
                let mut body = ids;
                body.insert("messages".to_owned(), messages.into());
                ("memories", Value::Object(body))
            }
        };
        self.send_only(Method::POST, path.to_owned(), Some(&body), values)
            .await
    }

    /// Deletes all memories that fit all ids of the scope.
    ///
    /// # Errors
    ///
    /// The scope does not fit, or the service refused to delete them.
    pub async fn clear(&self, scope: &MemoryScope, values: &Values) -> Result<()> {
        check_filters(self.service, &scope.filters())?;
        let ids = scope.ids();
        let ids = ids.map(|(name, id)| format!("{name}={}", utf8_percent_encode(id, ID)));
        let folder = match self.service {
            Mem0Service::Platform => "v1/memories/",
            Mem0Service::SelfHosted => "memories",
        };
        let path = format!("{folder}?{}", ids.collect::<Vec<_>>().join("&"));
        self.send_only(Method::DELETE, path, None, values).await
    }

    /// Sends a request when only its status counts.
    async fn send_only(
        &self,
        method: Method,
        path: String,
        body: Option<&Value>,
        values: &Values,
    ) -> Result<()> {
        let answer = self.send(method, path, body, values).await?;
        // The service did the work. The rest is read so that the connection can be used again.
        let _ = answer.body.read(LONGEST_ANSWER).await;
        Ok(())
    }

    async fn send(
        &self,
        method: Method,
        path: String,
        body: Option<&Value>,
        values: &Values,
    ) -> Result<TransportResponse> {
        let bytes = body.map_or_default(Value::to_string);
        let mut request = TransportRequest::new(method, path, bytes);
        if body.is_some() {
            let json = HeaderValue::from_static("application/json");
            request.headers.insert(CONTENT_TYPE, json);
        }
        request.call.context = values.typed().clone();
        let answer = self.transport.send(request).await;
        let answer = answer.map_err(|error| failed("Mem0 did not answer.").with_source(error))?;
        if answer.status.is_success() {
            return Ok(answer);
        }
        // The body can repeat what a person wrote, so it is not in the error.
        let text = format!("Mem0 answered with the status {}.", answer.status.as_u16());
        Err(failed(text).with_detail::<StatusCode>(answer.status))
    }
}

#[cfg(feature = "reqwest")]
mod ready {
    use std::time::Duration;

    use agent_framework_core::{Secret, Settings};
    use agent_framework_transport::HttpTransport;
    use http::header::AUTHORIZATION;
    use http::{HeaderMap, HeaderName};

    use super::{Error, ErrorKind, HeaderValue, Mem0Client, Mem0Service, PLATFORM_ADDRESS, Result};

    /// The longest silence of the service.
    const SILENCE: Duration = Duration::from_mins(5);

    impl Mem0Client {
        /// Talks to the platform of Mem0 with a key.
        ///
        /// # Errors
        ///
        /// The key is empty or has letters that a header cannot have.
        pub fn platform(api_key: &str) -> Result<Self> {
            Self::platform_at(PLATFORM_ADDRESS, api_key)
        }

        /// Talks to the platform of Mem0 with the key of the setting `api_key`. With the prefix `MEM0_` it is `MEM0_API_KEY`, as in
        /// the library of Mem0.
        ///
        /// # Errors
        ///
        /// The key is missing or not possible.
        pub fn from_settings(settings: &Settings) -> Result<Self> {
            let key: Secret = settings.required("api_key", None)?;
            Self::platform(key.expose())
        }

        /// The same as [`platform`](Self::platform), at another address.
        ///
        /// # Errors
        ///
        /// The address is not a URL, or the key is not possible.
        pub fn platform_at(address: &str, api_key: &str) -> Result<Self> {
            let key = api_key.trim();
            if key.is_empty() {
                let text = "Mem0 needs an API key.";
                return Err(Error::new(ErrorKind::SettingNotFound, text));
            }
            let header = (AUTHORIZATION, format!("Token {key}"));
            Self::ready(address, Some(header), Mem0Service::Platform)
        }

        /// Talks to a server of your own. A server without a sign-in needs no key.
        ///
        /// # Errors
        ///
        /// The address is not a URL, or the key is not possible.
        pub fn self_hosted(address: &str, api_key: Option<&str>) -> Result<Self> {
            let header = HeaderName::from_static("x-api-key");
            let header = api_key.map(|key| (header, key.trim().to_owned()));
            Self::ready(address, header, Mem0Service::SelfHosted)
        }

        fn ready(
            address: &str,
            credential: Option<(HeaderName, String)>,
            service: Mem0Service,
        ) -> Result<Self> {
            let mut headers = HeaderMap::new();
            if let Some((name, key)) = credential {
                let mut key = HeaderValue::from_str(&key).map_err(|_| {
                    let text = "The API key of Mem0 has letters that are not possible.";
                    Error::new(ErrorKind::InvalidValue, text)
                })?;
                key.set_sensitive(true);
                headers.insert(name, key);
            }
            let transport = HttpTransport::new(address).map_err(|error| {
                let text = "The address of Mem0 is not possible.";
                Error::new(ErrorKind::InvalidValue, text).with_source(error)
            })?;
            let transport = transport.with_headers(headers).with_silence(SILENCE);
            Ok(Self::new(transport, service))
        }
    }
}

impl fmt::Debug for Mem0Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Mem0Client")
            .field("service", &self.service)
            .field("address", &self.transport.server_address())
            .finish_non_exhaustive()
    }
}

fn failed(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::Integration, text)
}
