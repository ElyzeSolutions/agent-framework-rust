//! A caller, and a store that a test can break.
#![expect(dead_code, reason = "each test target uses another part")]

pub(crate) mod tools;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_agent::{SessionKey, SessionStore};
use agent_framework_core::types::{Error, Result};
use agent_framework_core::{BoxFuture, Session};
use agent_framework_foundry_hosting::{
    FoundryServer, HostConfig, RequestContext, RequestScope, SessionStores,
};
use agent_framework_foundry_hosting_invocations::InvocationsHost;
use agent_framework_testkit::in_time;
use axum::Router;
use axum::body::{Body, BodyDataStream};
use axum::response::Response;
use futures_util::StreamExt as _;
use http::{HeaderMap, HeaderValue, Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt as _;

pub(crate) type Event = (String, Value);

/// The settings of a server on your own machine. Its caller gets no comments in a silent stream.
pub(crate) fn local() -> HostConfig {
    HostConfig {
        silence: None,
        ..HostConfig::default()
    }
}

/// The settings in the service.
pub(crate) fn hosted(session: &str) -> HostConfig {
    HostConfig {
        is_hosted: true,
        session_id: session.to_owned(),
        ..local()
    }
}

/// Somebody who calls a host.
#[derive(Clone)]
pub(crate) struct Caller {
    router: Router,
    session: Option<String>,
    headers: HeaderMap,
}

impl Caller {
    /// Uses the session `session`.
    pub(crate) fn new(host: InvocationsHost, config: HostConfig) -> Self {
        let server = FoundryServer::from(config).with(host).unwrap();
        Self {
            router: server.into_router(),
            session: Some("session".to_owned()),
            headers: HeaderMap::new(),
        }
    }

    pub(crate) fn local(host: InvocationsHost) -> Self {
        Self::new(host, local())
    }

    /// A caller in the service. The settings do not know the session.
    pub(crate) fn hosted(host: InvocationsHost) -> Self {
        Self::new(host, hosted("")).as_user("user-1", "call-1")
    }

    pub(crate) fn with_session(&self, session: &str) -> Self {
        Self {
            session: Some(session.to_owned()),
            ..self.clone()
        }
    }

    pub(crate) fn without_session(&self) -> Self {
        Self {
            session: None,
            ..self.clone()
        }
    }

    pub(crate) fn with_header(&self, name: &'static str, value: &str) -> Self {
        let mut caller = self.clone();
        let bytes: Vec<u8> = value.chars().map(|it| u8::try_from(it).unwrap()).collect();
        let value = HeaderValue::from_bytes(&bytes).unwrap();
        caller.headers.insert(name, value);
        caller
    }

    pub(crate) fn as_user(&self, user: &str, call: &str) -> Self {
        let caller = self.with_header("x-agent-user-id", user);
        caller.with_header("x-agent-foundry-call-id", call)
    }

    pub(crate) async fn ask(&self, method: &str, path: &str, body: impl Into<Body>) -> Response {
        let mut request = Request::builder().method(method).uri(path);
        request.headers_mut().unwrap().clone_from(&self.headers);
        let request = request.body(body.into()).unwrap();
        in_time(self.router.clone().oneshot(request)).await.unwrap()
    }

    /// Sends a turn and gives the answer before anybody reads it.
    pub(crate) async fn open(&self, body: &Value) -> Response {
        let query = self.session.as_ref();
        let query = query.map(|id| format!("?agent_session_id={id}"));
        let path = format!("/invocations{}", query.unwrap_or_default());
        self.ask("POST", &path, body.to_string()).await
    }

    pub(crate) async fn send(&self, body: &Value) -> Reply {
        read(self.open(body).await).await
    }

    pub(crate) async fn say(&self, text: &str, is_stream: bool) -> Reply {
        self.send(&json!({"messages": text, "stream": is_stream}))
            .await
    }

    /// Answers all questions of an answer in the same way.
    pub(crate) async fn decide(&self, asked: &Reply, approved: bool, is_stream: bool) -> Reply {
        let ids = asked.request_ids().into_iter();
        let responses: BTreeMap<String, Value> =
            ids.map(|id| (id, json!({"approved": approved}))).collect();
        self.send(&json!({"responses": responses, "stream": is_stream}))
            .await
    }
}

/// An answer that somebody read to its end.
#[derive(Debug, Clone)]
pub(crate) struct Reply {
    pub(crate) status: StatusCode,
    pub(crate) headers: HeaderMap,
    pub(crate) body: String,
}

pub(crate) async fn read(response: Response) -> Reply {
    let (parts, body) = response.into_parts();
    let body = in_time(axum::body::to_bytes(body, 1 << 26)).await.unwrap();
    Reply {
        status: parts.status,
        headers: parts.headers,
        body: String::from_utf8(body.to_vec()).unwrap(),
    }
}

/// The events in a text. It skips comments.
pub(crate) fn events(text: &str) -> Vec<Event> {
    let frames = text
        .split("\n\n")
        .filter(|frame| frame.starts_with("event: "));
    let frames = frames.map(|frame| frame.split_once('\n').unwrap());
    let event = |(name, data): (&str, &str)| {
        let data = data.strip_prefix("data: ").unwrap();
        let name = name.strip_prefix("event: ").unwrap().to_owned();
        (name, serde_json::from_str(data).unwrap())
    };
    frames.map(event).collect()
}

pub(crate) fn delta(text: &str) -> Event {
    ("delta".to_owned(), json!({"text": text}))
}

pub(crate) fn done(session: &str) -> Event {
    ("done".to_owned(), json!({"session_id": session}))
}

impl Reply {
    pub(crate) fn is_stream(&self) -> bool {
        self.headers["content-type"]
            .to_str()
            .unwrap()
            .starts_with("text/event-stream")
    }

    pub(crate) fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap()
    }

    pub(crate) fn events(&self) -> Vec<Event> {
        assert!(self.is_stream(), "{self:?}");
        events(&self.body)
    }

    /// The texts of the events `delta`.
    pub(crate) fn deltas(&self) -> Vec<String> {
        let events = self.events().into_iter();
        let deltas = events.filter(|(name, _)| name == "delta");
        deltas
            .map(|(_, data)| data["text"].as_str().unwrap().to_owned())
            .collect()
    }

    /// The text of an answer that worked.
    pub(crate) fn text(&self) -> String {
        assert_eq!(self.status, StatusCode::OK, "{self:?}");
        if self.is_stream() {
            assert_eq!(self.events().last().unwrap().0, "done", "{self:?}");
            return self.deltas().concat();
        }
        self.json()["response"].as_str().unwrap().to_owned()
    }

    /// What the agent asks from the caller.
    pub(crate) fn requests(&self) -> Vec<Value> {
        if self.is_stream() {
            let events = self.events().into_iter();
            let requests = events.filter(|(name, _)| name == "request_info");
            return requests.map(|(_, data)| data).collect();
        }
        let body = self.json();
        body["requests"].as_array().cloned().unwrap_or_default()
    }

    pub(crate) fn request_ids(&self) -> Vec<String> {
        let id = |request: &Value| request["request_id"].as_str().map(str::to_owned);
        self.requests().iter().filter_map(id).collect()
    }

    /// The status, the code and the text of a failure, in both forms.
    pub(crate) fn failure(&self) -> (u64, String, String) {
        let error = if self.is_stream() {
            let (name, error) = self.events().pop().unwrap();
            assert_eq!(name, "error", "{self:?}");
            error
        } else {
            let error = self.json()["error"].clone();
            assert_eq!(error["status"], self.status.as_u16(), "{self:?}");
            error
        };
        let text = |name: &str| error[name].as_str().unwrap().to_owned();
        (
            error["status"].as_u64().unwrap(),
            text("code"),
            text("message"),
        )
    }

    pub(crate) fn assert_failure(&self, status: u64, code: &str, text: &str) {
        let expected = (status, code.to_owned(), text.to_owned());
        assert_eq!(self.failure(), expected);
    }

    /// The general failure, which says nothing about its reason.
    pub(crate) fn assert_broken(&self) {
        self.assert_failure(500, "invocation_failed", "Agent invocation failed.");
    }

    pub(crate) fn assert_unprepared(&self) {
        let text = "Failed to prepare invocation request.";
        self.assert_failure(500, "request_preparation_failed", text);
    }

    pub(crate) fn assert_locked(&self) {
        assert!(!self.is_stream());
        self.assert_failure(
            400,
            "conversation_locked",
            "Another request is currently operating on this session. Please retry in a few seconds.",
        );
    }

    pub(crate) fn assert_conflict(&self) {
        let text = "Another request advanced this agent session; reload before retrying.";
        self.assert_failure(409, "session_conflict", text);
    }
}

/// Reads an answer event by event.
pub(crate) struct Reader(BodyDataStream);

impl Reader {
    pub(crate) fn new(response: Response) -> Self {
        Self(response.into_body().into_data_stream())
    }

    pub(crate) async fn next(&mut self) -> Option<String> {
        let part = in_time(self.0.next()).await?;
        Some(String::from_utf8(part.unwrap().to_vec()).unwrap())
    }
}

/// Waits until something is true.
pub(crate) async fn until(is_true: impl Fn() -> bool) {
    in_time(async {
        while !is_true() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await;
}

/// Sessions of a program in the memory. A save can break, and it can wait. A clone is the same store.
#[derive(Clone, Default)]
pub(crate) struct Sessions(Arc<Inner>);

#[derive(Default)]
struct Inner {
    items: Mutex<BTreeMap<String, Value>>,
    saved: Mutex<Vec<(String, Value)>>,
    loads: Mutex<Vec<String>>,
    contexts: Mutex<Vec<RequestContext>>,
    faults: Mutex<Faults>,
}

#[derive(Default)]
struct Faults {
    load: Option<Error>,
    save: Option<Error>,
    is_held: bool,
}

impl Sessions {
    pub(crate) fn put(&self, id: &str, session: &Session) {
        let value = serde_json::to_value(session).unwrap();
        self.0.items.lock().unwrap().insert(id.to_owned(), value);
    }

    pub(crate) fn get(&self, id: &str) -> Option<Session> {
        let value = self.0.items.lock().unwrap().get(id).cloned()?;
        Some(serde_json::from_value(value).unwrap())
    }

    /// A value in the state of a saved session.
    pub(crate) fn state(&self, id: &str, name: &str) -> Option<Value> {
        self.get(id)?.get(name).unwrap()
    }

    pub(crate) fn fail_load(&self, error: Error) {
        self.0.faults.lock().unwrap().load = Some(error);
    }

    pub(crate) fn fail_save(&self, error: Option<Error>) {
        self.0.faults.lock().unwrap().save = error;
    }

    /// Saves wait until somebody calls it with `false`.
    pub(crate) fn hold(&self, is_held: bool) {
        self.0.faults.lock().unwrap().is_held = is_held;
    }

    /// The ids and the sessions of all calls of a save, also of the ones that failed or wait.
    pub(crate) fn saved(&self) -> Vec<(String, Value)> {
        self.0.saved.lock().unwrap().clone()
    }

    pub(crate) fn loads(&self) -> Vec<String> {
        self.0.loads.lock().unwrap().clone()
    }

    /// Who asked for the store, one time for each turn.
    pub(crate) fn contexts(&self) -> Vec<RequestContext> {
        self.0.contexts.lock().unwrap().clone()
    }
}

impl SessionStores for Sessions {
    fn for_request(
        &self,
        _: Option<&RequestScope>,
        context: &RequestContext,
    ) -> Arc<dyn SessionStore> {
        self.0.contexts.lock().unwrap().push(context.clone());
        Arc::new(self.clone())
    }
}

/// The id, and in the service also the owners.
fn name(key: &SessionKey) -> String {
    let owners = key.owners().iter().map(|(name, id)| format!("{name}={id}"));
    let parts: Vec<String> = owners.chain([key.session_id().to_owned()]).collect();
    parts.join("|")
}

impl SessionStore for Sessions {
    fn load<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<Option<Session>>> {
        Box::pin(async move {
            self.0.loads.lock().unwrap().push(name(key));
            match self.0.faults.lock().unwrap().load.clone() {
                Some(error) => Err(error),
                None => Ok(self.get(&name(key))),
            }
        })
    }

    fn save<'a>(&'a self, key: &'a SessionKey, session: &'a Session) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let value = serde_json::to_value(session)?;
            self.0
                .saved
                .lock()
                .unwrap()
                .push((name(key), value.clone()));
            until(|| !self.0.faults.lock().unwrap().is_held).await;
            if let Some(error) = self.0.faults.lock().unwrap().save.clone() {
                return Err(error);
            }
            self.0.items.lock().unwrap().insert(name(key), value);
            Ok(())
        })
    }

    fn delete<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            self.0.items.lock().unwrap().remove(&name(key));
            Ok(())
        })
    }
}
