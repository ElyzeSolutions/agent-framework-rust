//! The requests to the server.

use std::sync::Arc;

use agent_framework_transport::{HttpTransport, Transport};
use agent_framework_types::{Error, ErrorKind, Result};
use agent_framework_vectors::store::http::{Call, JsonService, ServiceError, escape};
use http::{HeaderMap, HeaderValue, Method, Uri};
use serde_json::Value;

use crate::{QdrantSettings, STORE};

const DEFAULT_URL: &str = "http://localhost:6333";
const DEFAULT_PORT: u16 = 6333;

/// The server, for a store and all its collections.
#[derive(Debug, Clone)]
pub(crate) struct Client(JsonService);

impl Client {
    pub(crate) fn over(transport: Arc<dyn Transport>) -> Self {
        Self(JsonService::new(STORE, transport))
    }

    pub(crate) fn connect(settings: &QdrantSettings) -> Result<Self> {
        let wrong = |text: &str| Error::new(ErrorKind::InvalidValue, text);
        let address = with_port(settings.url.as_deref().unwrap_or(DEFAULT_URL))
            .ok_or_else(|| wrong("The address of the Qdrant server is not a URL."))?;
        let mut headers = HeaderMap::new();
        if let Some(key) = &settings.api_key {
            let key = HeaderValue::from_str(key.expose());
            let mut key = key.map_err(|error| {
                wrong("The key for Qdrant has a letter that a header cannot have.")
                    .with_source(error)
            })?;
            key.set_sensitive(true);
            headers.insert("api-key", key);
        }
        let transport = HttpTransport::new(&address)
            .map_err(|error| wrong("The Qdrant server cannot be used.").with_source(error))?;
        Ok(Self::over(Arc::new(transport.with_headers(headers))))
    }

    /// Sends a request and gives the part `result` of the answer.
    pub(crate) async fn send(&self, call: Call) -> Result<Value, ServiceError> {
        let mut body = self.0.send(call).await?.body;
        body.get_mut("result")
            .map(Value::take)
            .ok_or_else(|| invalid("has no result"))
    }

    pub(crate) async fn exists(&self, collection: &str) -> Result<bool, ServiceError> {
        let call = Call::new(Method::GET, format!("{}/exists", path(collection)));
        let answer = self.send(call).await?;
        let exists = answer.get("exists").and_then(Value::as_bool);
        exists.ok_or_else(|| invalid("does not say if the collection exists"))
    }

    pub(crate) async fn names(&self) -> Result<Vec<String>, ServiceError> {
        let answer = self.send(Call::new(Method::GET, "collections")).await?;
        let name = |item: &Value| Some(item.get("name")?.as_str()?.to_owned());
        let names = answer.get("collections").and_then(Value::as_array);
        names
            .and_then(|items| items.iter().map(name).collect())
            .ok_or_else(|| invalid("has no list of collections"))
    }

    /// Deletes a collection when it is there.
    pub(crate) async fn delete(&self, collection: &str, timeout: Option<u64>) -> Result<()> {
        if !self.exists(collection).await? {
            return Ok(());
        }
        let mut call = Call::new(Method::DELETE, path(collection));
        if let Some(timeout) = timeout {
            call = call.query("timeout", timeout);
        }
        if self.send(call).await?.as_bool() != Some(true) {
            let text = format!("Qdrant did not delete collection '{collection}'.");
            return Err(Error::new(ErrorKind::Integration, text));
        }
        Ok(())
    }
}

pub(crate) fn invalid(what: &str) -> ServiceError {
    ServiceError::invalid(STORE, what)
}

/// Takes a part out of an answer. Null when it is not there.
pub(crate) fn take(answer: &mut Value, name: &str) -> Value {
    answer.get_mut(name).map_or(Value::Null, Value::take)
}

/// The path of a collection.
pub(crate) fn path(collection: &str) -> String {
    format!("collections/{}", escape(collection))
}

/// The rules of the server for a name. They also keep the name in its place in the path.
pub(crate) fn check_name(name: &str) -> Result<()> {
    let is_wrong = |letter: char| letter.is_control() || r#"<>:"/\|?*"#.contains(letter);
    if name.is_empty() || name.len() > 255 || name == "." || name == ".." || name.contains(is_wrong)
    {
        return Err(Error::new(
            ErrorKind::InvalidValue,
            "A Qdrant collection name must have 1 to 255 letters without control letters and without <>:\"/\\|?*.",
        ));
    }
    Ok(())
}

/// Adds the port of Qdrant to an address without one, as the other clients of Qdrant do.
fn with_port(url: &str) -> Option<String> {
    let uri: Uri = url.trim().parse().ok()?;
    let scheme = uri.scheme_str()?;
    if !matches!(scheme, "http" | "https") {
        return None;
    }
    let authority = uri.authority()?;
    let port = match uri.port() {
        Some(_) => String::new(),
        None => format!(":{DEFAULT_PORT}"),
    };
    Some(format!("{scheme}://{authority}{port}{}", uri.path()))
}

#[cfg(test)]
mod tests {
    use super::with_port;

    #[test]
    fn an_address_without_a_port_gets_the_port_of_qdrant() {
        for (url, expected) in [
            ("https://q.example", Some("https://q.example:6333/")),
            ("https://q.example:443", Some("https://q.example:443/")),
            ("http://[::1]/api", Some("http://[::1]:6333/api")),
            ("localhost", None),
            ("ftp://q.example", None),
            ("", None),
        ] {
            assert_eq!(with_port(url).as_deref(), expected, "{url}");
        }
    }
}
