//! The state store of a Foundry project.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::JsonMap;
use agent_framework_hosting::{Shelf, ShelfLimits};
use agent_framework_transport::{Transport, TransportRequest, encoded, request_id};
use http::header::{CONTENT_TYPE, IF_MATCH};
use http::{HeaderValue, Method, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::OnceCell;

use super::{
    KeyPage, StateItem, StateStore, StateStores, StoreError, StoreErrorKind, StoreResult,
    WriteRule, check_key,
};
use crate::CallId;
use crate::hash::segment;

/// The service forgets a value that nobody wrote for this time: 30 days.
pub(super) const LIFE: Duration = Duration::from_hours(30 * 24);
const LONGEST_BODY: usize = 64 * 1024 * 1024;
/// Only a read comes again after a short problem. A second write could meet the result of the first one.
const READS: u32 = 3;
const PAUSE: Duration = Duration::from_millis(200);

/// The state stores of a Foundry project. A clone is the same connection.
///
/// It asks one time for each name whether the store is there, and remembers the 256 names that were used last.
#[derive(Clone)]
pub struct HttpStateStores(Arc<Inner>);

struct Inner {
    transport: Arc<dyn Transport>,
    known: Shelf<String, Arc<OnceCell<()>>>,
}

impl fmt::Debug for HttpStateStores {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HttpStateStores")
    }
}

impl HttpStateStores {
    /// Uses this connection. Its address is the one of the project, and it adds the login for the scope `https://ai.azure.com/.default`.
    #[must_use]
    pub fn new(transport: Arc<dyn Transport>) -> Self {
        let limits = ShelfLimits {
            entries: 256,
            idle: None,
        };
        let known = Shelf::new(limits);
        Self(Arc::new(Inner { transport, known }))
    }

    /// Connects to the project of these settings.
    ///
    /// # Errors
    ///
    /// The address of the project is missing or wrong.
    #[cfg(feature = "reqwest")]
    pub fn connect(
        config: &crate::HostConfig,
        credential: Arc<dyn agent_framework_transport::TokenCredential>,
    ) -> agent_framework_core::types::Result<Self> {
        use agent_framework_core::Settings;
        use agent_framework_core::telemetry::UserAgent;
        use agent_framework_transport::{HttpTransport, Login, ScopedToken};

        use crate::config::wrong;

        let endpoint = config.project_endpoint.trim_end_matches('/');
        let endpoint = endpoint.strip_suffix("/storage").unwrap_or(endpoint);
        if endpoint.is_empty() {
            return Err(wrong(
                "The 'FOUNDRY_PROJECT_ENDPOINT' environment variable is required. In hosted environments, the Azure AI Foundry \
                 platform must set this variable.",
            ));
        }
        let http = HttpTransport::new(endpoint).map_err(|error| {
            wrong(format!("The state store cannot connect: {error}")).with_source(error)
        })?;
        let token = ScopedToken::new(credential, "https://ai.azure.com/.default");
        let mut headers = http::HeaderMap::new();
        UserAgent::new(&Settings::new("")).add_to(&mut headers);
        let login = Login::new(Arc::new(http), headers).with_token(Arc::new(token));
        Ok(Self::new(Arc::new(login)))
    }
}

impl StateStores for HttpStateStores {
    fn open<'a>(
        &'a self,
        name: &'a str,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<Arc<dyn StateStore>>> {
        Box::pin(async move {
            let known = self.0.known.get(&name.to_owned());
            let known = known.unwrap_or_else(|| {
                let new = Arc::default();
                self.0.known.put(name.to_owned(), Arc::clone(&new));
                new
            });
            // Requests at the same time wait for one answer. A failed one is not kept, so the next request asks again.
            known
                .get_or_try_init(|| self.0.find_or_make(name, call))
                .await?;
            Ok(Arc::new(Store {
                inner: Arc::clone(&self.0),
                name: name.to_owned(),
            }) as Arc<dyn StateStore>)
        })
    }
}

impl Inner {
    async fn find_or_make(&self, name: &str, call: Option<&CallId>) -> StoreResult<()> {
        let path = format!("state_stores/{}", segment(name));
        match self.send(Method::GET, &path, Ask::of(call)).await {
            Err(error) if error.kind() == StoreErrorKind::NotFound => {}
            found => return found.map(drop),
        }
        let body = json!({
            "name": name,
            "user_isolation": true,
            "item_ttl_seconds": LIFE.as_secs(),
        });
        let ask = Ask {
            body: Some(body),
            ..Ask::of(call)
        };
        match self.send(Method::POST, "state_stores", ask).await {
            // Another container made it in the same moment.
            Err(error) if error.kind() == StoreErrorKind::Exists => {
                self.send(Method::GET, &path, Ask::of(call)).await.map(drop)
            }
            made => made.map(drop),
        }
    }

    async fn send(&self, method: Method, path: &str, ask: Ask<'_>) -> StoreResult<Value> {
        let tries = if method == Method::GET { READS } else { 1 };
        let mut pause = PAUSE;
        for _ in 1..tries {
            match self.send_once(&method, path, &ask).await {
                Err(Failed::Short(error)) => {
                    tracing::debug!(%error, "the state store has a problem, so the read comes again");
                }
                other => return other.map_err(Failed::error),
            }
            tokio::time::sleep(pause).await;
            pause *= 4;
        }
        let last = self.send_once(&method, path, &ask).await;
        last.map_err(Failed::error)
    }

    async fn send_once(&self, method: &Method, path: &str, ask: &Ask<'_>) -> Result<Value, Failed> {
        let request = ask.request(method, path)?;
        let answer = self.transport.send(request).await;
        // The path has the key in it, and the key can belong to a person. So no text of an error has the path.
        let answer = answer.map_err(|error| {
            Failed::Short(StoreError::new(
                StoreErrorKind::Unavailable,
                format!("The Foundry state store gave no answer: {error}"),
            ))
        })?;
        let (status, headers) = (answer.status, answer.headers);
        let body = answer.body.read(LONGEST_BODY).await;
        if !status.is_success() {
            let id = request_id(&headers).unwrap_or("none");
            return Err(refused(status, id));
        }
        let body = body.map_err(|error| {
            let text = format!("The answer of the Foundry state store broke off: {error}");
            Failed::Short(StoreError::new(StoreErrorKind::Unavailable, text))
        })?;
        if body.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&body).map_err(|_| Failed::Final(no_form()))
    }
}

/// An error, and whether the same read can work a moment later.
enum Failed {
    Short(StoreError),
    Final(StoreError),
}

impl Failed {
    fn error(self) -> StoreError {
        match self {
            Self::Short(error) | Self::Final(error) => error,
        }
    }
}

/// The body of a refusal can repeat a part of the value, so it goes nowhere.
fn refused(status: StatusCode, id: &str) -> Failed {
    let kind = match status {
        StatusCode::NOT_FOUND => StoreErrorKind::NotFound,
        StatusCode::CONFLICT => StoreErrorKind::Exists,
        StatusCode::PRECONDITION_FAILED => StoreErrorKind::Changed,
        StatusCode::BAD_REQUEST => StoreErrorKind::Invalid,
        _ => StoreErrorKind::Unavailable,
    };
    let text = format!(
        "Foundry storage request failed with HTTP {} (request id {id}).",
        status.as_u16()
    );
    let error = StoreError::new(kind, text);
    if status.is_server_error() || matches!(status.as_u16(), 408 | 429) {
        Failed::Short(error)
    } else {
        Failed::Final(error)
    }
}

fn no_form() -> StoreError {
    let text = "The Foundry state store answered with something that this version cannot read.";
    StoreError::new(StoreErrorKind::Unavailable, text)
}

#[derive(Default)]
struct Ask<'a> {
    call: Option<&'a CallId>,
    body: Option<Value>,
    if_match: Option<&'a str>,
    /// More of the query, encoded already.
    query: String,
}

impl<'a> Ask<'a> {
    fn of(call: Option<&'a CallId>) -> Self {
        Self {
            call,
            ..Self::default()
        }
    }

    fn request(&self, method: &Method, path: &str) -> Result<TransportRequest, Failed> {
        let invalid = |text: &str| Failed::Final(StoreError::new(StoreErrorKind::Invalid, text));
        let path = format!("storage/{path}?api-version=v1{}", self.query);
        let body = self.body.as_ref().map(Value::to_string);
        let mut request =
            TransportRequest::new(method.clone(), path, body.clone().unwrap_or_default());
        if body.is_some() {
            let json = HeaderValue::from_static("application/json; charset=utf-8");
            request.headers.insert(CONTENT_TYPE, json);
        }
        if let Some(call) = self.call {
            let header = call.header();
            let (name, value) =
                header.ok_or_else(|| invalid("The id of the call cannot be a header."))?;
            request.headers.insert(name, value);
        }
        if let Some(etag) = self.if_match {
            let etag = HeaderValue::from_str(etag);
            let etag = etag.map_err(|_| invalid("The mark of the value cannot be a header."))?;
            request.headers.insert(IF_MATCH, etag);
        }
        Ok(request)
    }
}

struct Store {
    inner: Arc<Inner>,
    name: String,
}

#[derive(Deserialize)]
struct Item {
    #[serde(default)]
    value: JsonMap,
    #[serde(default)]
    etag: Option<String>,
}

#[derive(Deserialize)]
struct Page {
    #[serde(default)]
    data: Vec<Key>,
    #[serde(default)]
    last_id: Option<String>,
    #[serde(default)]
    has_more: bool,
}

#[derive(Deserialize)]
struct Key {
    key: String,
}

fn read<T: for<'de> Deserialize<'de>>(value: Value) -> StoreResult<T> {
    serde_json::from_value(value).map_err(|_| no_form())
}

impl Store {
    fn path(&self) -> String {
        format!("state_stores/{}", segment(&self.name))
    }

    fn item(&self, key: &str) -> StoreResult<String> {
        check_key(key)?;
        Ok(format!("{}/items/{}", self.path(), segment(key)))
    }

    /// The store itself can be gone. Then the next request must make it again.
    fn forget_missing<T>(&self, result: StoreResult<T>) -> StoreResult<T> {
        if let Err(error) = &result
            && error.kind() == StoreErrorKind::NotFound
        {
            self.inner.known.remove(&self.name);
        }
        result
    }
}

impl StateStore for Store {
    fn get<'a>(
        &'a self,
        key: &'a str,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<Option<StateItem>>> {
        Box::pin(async move {
            let path = self.item(key)?;
            let found = self.inner.send(Method::GET, &path, Ask::of(call)).await;
            let item: Item = match found {
                Ok(found) => read(found)?,
                Err(error) if error.kind() == StoreErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(error),
            };
            Ok(Some(StateItem {
                value: item.value,
                etag: item.etag.unwrap_or_default(),
            }))
        })
    }

    fn put<'a>(
        &'a self,
        key: &'a str,
        value: JsonMap,
        rule: WriteRule<'a>,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<String>> {
        Box::pin(async move {
            let (method, path, body) = match rule {
                WriteRule::New => {
                    check_key(key)?;
                    let body = json!({"key": key, "value": value});
                    (Method::POST, format!("{}/items", self.path()), body)
                }
                _ => (Method::PUT, self.item(key)?, json!({"value": value})),
            };
            let ask = Ask {
                body: Some(body),
                if_match: match rule {
                    WriteRule::Same(etag) => Some(etag),
                    WriteRule::Always | WriteRule::New => None,
                },
                ..Ask::of(call)
            };
            let written = self.inner.send(method, &path, ask).await;
            let item: Item = read(self.forget_missing(written)?)?;
            Ok(item.etag.unwrap_or_default())
        })
    }

    fn delete<'a>(
        &'a self,
        key: &'a str,
        etag: Option<&'a str>,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        Box::pin(async move {
            let path = self.item(key)?;
            let ask = Ask {
                if_match: etag,
                ..Ask::of(call)
            };
            let deleted = self.inner.send(Method::DELETE, &path, ask).await;
            match deleted {
                // Without an id there was nothing to delete.
                Ok(deleted) => Ok(deleted.get("id").is_some_and(|id| !id.is_null())),
                Err(error) if error.kind() == StoreErrorKind::NotFound => Ok(false),
                Err(error) => Err(error),
            }
        })
    }

    fn keys<'a>(
        &'a self,
        after: Option<&'a str>,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<KeyPage>> {
        Box::pin(async move {
            let after = after.map(|after| format!("&after={}", encoded(after)));
            let ask = Ask {
                query: format!("{}&order=desc", after.unwrap_or_default()),
                ..Ask::of(call)
            };
            let path = format!("{}/items:keys", self.path());
            let found = self.inner.send(Method::GET, &path, ask).await;
            let page: Page = read(self.forget_missing(found)?)?;
            Ok(KeyPage {
                keys: page.data.into_iter().map(|key| key.key).collect(),
                next: page.last_id.filter(|_| page.has_more),
            })
        })
    }
}
