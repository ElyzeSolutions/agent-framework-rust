//! Who sends the requests.

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};
use std::sync::Arc;

use agent_framework_core::types::{Error, Result};
use agent_framework_core::{Clock, SystemClock};
use agent_framework_transport::{
    BoxFuture, TokenCredential, Transport, TransportError, TransportErrorKind, TransportRequest,
    TransportResponse, http_date, secret_header,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use hmac::{Hmac, KeyInit as _, Mac as _};
use http::header::{AUTHORIZATION, CONTENT_TYPE, HeaderName, HeaderValue, IF_MATCH, IF_NONE_MATCH};
use sha2::Sha256;

use crate::name::invalid;

/// The scope of a token for Azure Storage.
pub const STORAGE_SCOPE: &str = "https://storage.azure.com/.default";

/// The right to use an account.
#[derive(Clone)]
pub struct BlobCredential(pub(crate) Kind);

#[derive(Clone)]
pub(crate) enum Kind {
    Token(Arc<dyn TokenCredential>),
    Key { account: Arc<str>, key: Arc<[u8]> },
}

impl BlobCredential {
    /// An identity of Microsoft Entra. It needs the role `Storage Blob Data Contributor`.
    pub fn token(credential: impl TokenCredential + 'static) -> Self {
        Self(Kind::Token(Arc::new(credential)))
    }

    /// A key of an account, as the portal shows it. Who has it can do everything with the account, so prefer an identity.
    ///
    /// # Errors
    ///
    /// The key is not base64.
    pub fn key(account: impl Into<Arc<str>>, key: &str) -> Result<Self> {
        // The error of the decoder names letters of the key, so it is not a cause here.
        let key = STANDARD.decode(key.trim());
        let key = key.map_err(|_| invalid("The key of the storage account is not base64."))?;
        Ok(Self(Kind::Key {
            account: account.into(),
            key: key.into(),
        }))
    }
}

impl fmt::Debug for BlobCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.0 {
            Kind::Token(_) => "BlobCredential::Token",
            Kind::Key { .. } => "BlobCredential::Key",
        })
    }
}

/// Signs each request with the key of the account.
pub(crate) struct Signed<T> {
    pub(crate) inner: T,
    pub(crate) account: Arc<str>,
    pub(crate) key: Arc<[u8]>,
    /// The path of the address, without a slash at its end. Only the emulator has one.
    pub(crate) base: String,
    pub(crate) clock: Arc<dyn Clock>,
}

impl<T> Signed<T> {
    pub(crate) fn new(inner: T, account: Arc<str>, key: Arc<[u8]>, base: String) -> Self {
        let clock = Arc::new(SystemClock);
        Self {
            inner,
            account,
            key,
            base,
            clock,
        }
    }

    fn sign(&self, request: &mut TransportRequest) -> Result<(), TransportError> {
        let date = HeaderValue::from_str(&http_date(self.clock.wall()));
        let date = date.map_err(|_| failed("the date is not valid"))?;
        request.headers.insert("x-ms-date", date);
        let mac = Hmac::<Sha256>::new_from_slice(&self.key);
        let mut mac = mac.map_err(|_| failed("the key of the account is not valid"))?;
        mac.update(self.text_to_sign(request).as_bytes());
        let signature = STANDARD.encode(mac.finalize().into_bytes());
        let value = secret_header(&format!("SharedKey {}:{signature}", self.account))?;
        request.headers.insert(AUTHORIZATION, value);
        Ok(())
    }

    /// "Authorize with Shared Key" in the documentation of the service.
    fn text_to_sign(&self, request: &TransportRequest) -> String {
        let header = |name: &HeaderName| {
            let value = request.headers.get(name);
            value.map_or_else(String::new, text_of)
        };
        let length = match request.body.len() {
            0 => String::new(),
            length => length.to_string(),
        };
        // Encoding, language, length, MD5, type, date, modified since, match, none match, unmodified since, range.
        let mut text = format!(
            "{}\n\n\n{length}\n\n{}\n\n\n{}\n{}\n\n\n",
            request.method,
            header(&CONTENT_TYPE),
            header(&IF_MATCH),
            header(&IF_NONE_MATCH),
        );
        let own = request.headers.iter();
        let own = own.filter(|(name, _)| name.as_str().starts_with("x-ms-"));
        let own: BTreeMap<_, _> = own.map(|(name, value)| (name.as_str(), value)).collect();
        for (name, value) in own {
            // Writing to a text never fails.
            let _ = writeln!(text, "{name}:{}", text_of(value));
        }
        let (path, query) = request.path.split_once('?').unwrap_or((&request.path, ""));
        let _ = write!(text, "/{}{}/{path}", self.account, self.base);
        let query: BTreeMap<_, _> = query
            .split('&')
            .filter_map(|it| it.split_once('='))
            .collect();
        for (name, value) in query {
            let _ = write!(text, "\n{name}:{value}");
        }
        text
    }
}

fn text_of(value: &HeaderValue) -> String {
    String::from_utf8_lossy(value.as_bytes()).trim().to_owned()
}

impl<T: Transport> Transport for Signed<T> {
    fn send(
        &self,
        mut request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        Box::pin(async move {
            self.sign(&mut request)?;
            self.inner.send(request).await
        })
    }

    fn server_address(&self) -> Option<&str> {
        self.inner.server_address()
    }
}

fn failed(message: &'static str) -> TransportError {
    TransportError::new(TransportErrorKind::Credential, message)
}

/// The path of an address, without a slash at its end. A token goes only to an address with TLS.
pub(crate) fn check_address(address: &str, credential: &BlobCredential) -> Result<String, Error> {
    let lower = address.to_ascii_lowercase();
    let is_secure = lower.starts_with("https://");
    if !is_secure && (matches!(credential.0, Kind::Token(_)) || !lower.starts_with("http://")) {
        return Err(invalid(
            "The address of the storage account must start with https://.",
        ));
    }
    if address.contains(['?', '#', '@']) {
        return Err(invalid(
            "The address of the storage account must not have a query or a sign-in.",
        ));
    }
    let after = address.split_once("://").map_or("", |(_, after)| after);
    let path = after.split_once('/').map_or("", |(_, path)| path);
    let path = path.trim_matches('/');
    Ok(match path {
        "" => String::new(),
        path => format!("/{path}"),
    })
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use agent_framework_testkit::FakeTransport;
    use http::Method;

    use super::*;

    /// The public key of the emulator.
    const KEY: &str =
        "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==";

    struct Fixed;

    impl Clock for Fixed {
        fn now(&self) -> std::time::Instant {
            std::time::Instant::now()
        }

        fn wall(&self) -> SystemTime {
            // Thu, 31 Dec 2026 08:00:00 GMT
            SystemTime::UNIX_EPOCH + Duration::from_hours(499_640)
        }
    }

    async fn signature(account: &str, base: &str, request: TransportRequest) -> String {
        let service = FakeTransport::new();
        let key = STANDARD.decode(KEY).unwrap();
        let mut signed = Signed::new(service.clone(), account.into(), key.into(), base.into());
        signed.clock = Arc::new(Fixed);
        signed.send(request).await.unwrap();
        let sent = service.sent();
        assert!(sent[0].headers[AUTHORIZATION].is_sensitive());
        sent[0].headers[AUTHORIZATION].to_str().unwrap().to_owned()
    }

    fn request(method: Method, path: &str, body: &'static str) -> TransportRequest {
        let mut request = TransportRequest::new(method, path, body);
        let version = HeaderValue::from_static("2021-12-02");
        request.headers.insert("x-ms-version", version);
        request
    }

    /// The signatures are from version 12.31.1 of the Python library of Microsoft.
    #[tokio::test]
    async fn the_signature_is_the_one_of_the_library_of_microsoft() {
        let blob = "chat/v2/AB/CD.json";
        let mut put = request(Method::PUT, blob, "{\"a\":1}");
        for (name, value) in [
            ("x-ms-blob-type", "BlockBlob"),
            ("content-type", "application/json"),
            ("x-ms-meta-save", "id-1"),
            ("if-match", "\"0x8D\""),
        ] {
            put.headers.insert(name, HeaderValue::from_static(value));
        }
        assert_eq!(
            signature("acct", "", put).await,
            "SharedKey acct:8sCROucFjFSmLa5ChUqijZsknbms4JqbDzVeQUfWW8g="
        );
        let container = request(Method::PUT, "chat?restype=container", "");
        assert_eq!(
            signature("acct", "", container).await,
            "SharedKey acct:lbJIAlqIEg4Kh5XktscD3eXNNP8kuZyluw7iKxXc70Q="
        );
        let get = request(Method::GET, blob, "");
        assert_eq!(
            signature("devstoreaccount1", "/devstoreaccount1", get).await,
            "SharedKey devstoreaccount1:mlGR3j2XNukUMMeoc7yHHLn8TBKQX+WYydihUTXjo2s="
        );
    }
}
