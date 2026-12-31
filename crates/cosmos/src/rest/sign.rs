//! Who sends the requests.

use std::error::Error as StdError;
use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_core::{BoxFuture, Clock, SystemClock};
use agent_framework_transport::{
    Transport, TransportError, TransportErrorKind, TransportRequest, TransportResponse,
};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use hmac::{Hmac, KeyInit, Mac};
use http::HeaderValue;
use http::header::AUTHORIZATION;
use percent_encoding::percent_decode_str;
use sha2::Sha256;

use super::path::encoded;
use crate::time::http_date;

/// The scope of a token for Azure Cosmos DB.
pub const COSMOS_SCOPE: &str = "https://cosmos.azure.com/.default";

/// Gives Microsoft Entra tokens. Keep a token until it is old, so that this is fast.
pub trait TokenCredential: Send + Sync {
    /// A token for this scope, without the word `Bearer`.
    fn token<'a>(
        &'a self,
        scope: &'a str,
    ) -> BoxFuture<'a, Result<Arc<str>, Box<dyn StdError + Send + Sync>>>;
}

/// The right to use an account.
#[derive(Clone)]
pub enum Credential {
    /// A key of the account.
    Key(AccountKey),
    /// An identity of Microsoft Entra.
    Token(Arc<dyn TokenCredential>),
}

/// A key of an account. It never appears in a log.
#[derive(Clone)]
pub struct AccountKey(Arc<[u8]>);

impl Credential {
    /// A key as the portal shows it.
    ///
    /// # Errors
    ///
    /// The text is not base64.
    pub fn key(key: &str) -> Result<Self, Error> {
        // The error of the decoder names letters of the key, so it is not a cause here.
        let bytes = STANDARD.decode(key.trim()).map_err(|_| {
            let text = "The key of the Azure Cosmos DB account is not base64.";
            Error::new(ErrorKind::InvalidValue, text)
        })?;
        Ok(Self::Key(AccountKey(bytes.into())))
    }

    /// An identity of Microsoft Entra.
    pub fn token(credential: impl TokenCredential + 'static) -> Self {
        Self::Token(Arc::new(credential))
    }
}

impl fmt::Debug for Credential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Key(_) => "Credential::Key",
            Self::Token(_) => "Credential::Token",
        })
    }
}

/// Adds the date and the signature that Azure Cosmos DB wants, and gives the request to another transport.
///
/// [`RestClient::connect`](super::RestClient::connect) does it for you. Use this type when your program has a transport of its own.
pub struct SignedTransport<T> {
    inner: T,
    credential: Credential,
    clock: Arc<dyn Clock>,
}

impl<T: Transport> SignedTransport<T> {
    /// Signs each request.
    pub fn new(inner: T, credential: Credential) -> Self {
        Self {
            inner,
            credential,
            clock: Arc::new(SystemClock),
        }
    }

    /// Takes the time from this clock.
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    async fn sign(&self, request: &mut TransportRequest) -> Result<(), TransportError> {
        let date = http_date(self.clock.wall());
        let signature = match &self.credential {
            Credential::Key(key) => {
                let text = text_to_sign(request, &date);
                format!("type=master&ver=1.0&sig={}", key.sign(&text)?)
            }
            Credential::Token(credential) => {
                let token = credential.token(COSMOS_SCOPE).await.map_err(|error| {
                    failed("there is no access token for Azure Cosmos DB").with_source(error)
                })?;
                format!("type=aad&ver=1.0&sig={token}")
            }
        };
        let header = |text: &str| {
            HeaderValue::from_str(text).map_err(|_| failed("the credential is not valid"))
        };
        let mut signature = header(&encoded(&signature))?;
        signature.set_sensitive(true);
        request.headers.insert("x-ms-date", header(&date)?);
        request.headers.insert(AUTHORIZATION, signature);
        Ok(())
    }
}

impl<T: Transport> Transport for SignedTransport<T> {
    fn send(
        &self,
        mut request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        Box::pin(async move {
            self.sign(&mut request).await?;
            self.inner.send(request).await
        })
    }

    fn server_address(&self) -> Option<&str> {
        self.inner.server_address()
    }
}

impl AccountKey {
    fn sign(&self, text: &str) -> Result<String, TransportError> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.0)
            .map_err(|_| failed("the key of the account is not valid"))?;
        mac.update(text.as_bytes());
        Ok(STANDARD.encode(mac.finalize().into_bytes()))
    }
}

/// The service signs the same text: the method, the type of the resource, its place, and the date.
fn text_to_sign(request: &TransportRequest, date: &str) -> String {
    let path = request.path.split('?').next().unwrap_or_default();
    let parts: Vec<_> = path.split('/').filter(|part| !part.is_empty()).collect();
    // A path is a list of pairs `<type>/<name>`. A request for all items of a type ends without a name.
    let (kind, place) = if parts.len() % 2 == 1 {
        let (kind, place) = parts.split_last().unwrap_or((&"", &[]));
        (*kind, place)
    } else {
        let kind = parts.iter().rev().nth(1).copied().unwrap_or_default();
        (kind, parts.as_slice())
    };
    let place: Vec<_> = place
        .iter()
        .map(|part| percent_decode_str(part).decode_utf8_lossy())
        .collect();
    format!(
        "{}\n{kind}\n{}\n{}\n\n",
        request.method.as_str().to_ascii_lowercase(),
        place.join("/"),
        date.to_ascii_lowercase()
    )
}

fn failed(message: &'static str) -> TransportError {
    TransportError::new(TransportErrorKind::Credential, message)
}

#[cfg(test)]
mod tests {
    use http::Method;

    use super::*;

    #[test]
    fn signs_the_text_of_the_documentation() {
        let date = "Thu, 27 Apr 2017 00:51:12 GMT";
        for (method, path, expected) in [
            (Method::GET, "dbs/ToDoList", "get\ndbs\ndbs/ToDoList\n"),
            (Method::POST, "dbs", "post\ndbs\n\n"),
            (Method::POST, "dbs/a%20b/colls", "post\ncolls\ndbs/a b\n"),
            (
                Method::POST,
                "dbs/A/colls/C/docs",
                "post\ndocs\ndbs/A/colls/C\n",
            ),
        ] {
            let request = TransportRequest::new(method, path, "");
            let text = text_to_sign(&request, date);
            assert_eq!(text, format!("{expected}thu, 27 apr 2017 00:51:12 gmt\n\n"));
        }
        // The example in "Access control on Azure Cosmos DB resources".
        let key = "dsZQi3KtZmCv1ljt3VNWNm7sQUF1y5rJfC6kv5JiwvW0EndXdDku/dkKBp8/ufDToSxLzR4y+O/0H/t4bQtVNw==";
        let Credential::Key(key) = Credential::key(key).unwrap() else {
            panic!("a key");
        };
        let request = TransportRequest::new(Method::GET, "dbs/ToDoList", "");
        let signature = key.sign(&text_to_sign(&request, date)).unwrap();
        assert_eq!(signature, "c09PEVJrgp2uQRkr934kFbTqhByc7TVr3OHyqlu+c+c=");
    }
}
