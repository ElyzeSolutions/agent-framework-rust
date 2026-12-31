//! A caller of a host, and short forms for contents and items.
#![expect(dead_code, reason = "each test target uses another part")]

pub(crate) mod approvals;
pub(crate) mod cites;
pub(crate) mod convert;
pub(crate) mod crash;
pub(crate) mod flows;
pub(crate) mod gated;
pub(crate) mod graphs;
pub(crate) mod models;
pub(crate) mod reply;
pub(crate) mod sessions;
pub(crate) mod signal;
pub(crate) mod states;
pub(crate) mod stores;
pub(crate) mod works;

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, Error, ErrorKind, JsonMap, Message, Result,
};
use agent_framework_core::{AgentSetup, ChatOptions, Session, keys};
use agent_framework_foundry_hosting::{
    AgentSource, FoundryServer, HostConfig, ParsedAgentRequest, Protocol, UriPolicy,
};
use agent_framework_foundry_hosting_responses::{
    InputFilter, MemoryResponses, ResponseStore, ResponsesHost, ResponsesRequest,
};
use agent_framework_testkit::{Act, ActingAgent, Recorder, agent_update, in_time};
use axum::Router;
use axum::body::Body;
use axum::response::Response;
use http::{HeaderMap, HeaderValue, Request};
use serde_json::{Value, json};
use tower::ServiceExt as _;

pub(crate) use self::reply::{Reader, Reply, bare, of_type, read, types};

/// A content in its JSON form.
pub(crate) fn content(value: Value) -> Content {
    serde_json::from_value(value).unwrap()
}

pub(crate) fn text(text: &str) -> Content {
    Content::text(text)
}

pub(crate) fn call(id: &str, name: &str, arguments: Value) -> Content {
    content(json!({"type": "function_call", "call_id": id, "name": name, "arguments": arguments}))
}

/// A JSON object as a map.
pub(crate) fn map(value: Value) -> JsonMap {
    serde_json::from_value(value).unwrap()
}

/// The updates for messages. Each message is one update without an id.
pub(crate) fn updates_of(messages: Vec<Message>) -> Vec<AgentResponseUpdate> {
    let update = |message: Message| {
        let mut update = agent_update(None, message.contents);
        update.role = Some(message.role);
        update
    };
    messages.into_iter().map(update).collect()
}

/// One update of the assistant for each list of contents.
pub(crate) fn stream(updates: Vec<Vec<Content>>) -> Act {
    let updates = updates.into_iter();
    Act::Stream(
        updates
            .map(|contents| agent_update(None, contents))
            .collect(),
    )
}

pub(crate) fn messages(messages: Vec<Message>) -> Act {
    Act::Stream(updates_of(messages))
}

/// Gives these updates and says something else at the end.
pub(crate) fn both(updates: Vec<AgentResponseUpdate>, last: AgentResponse) -> Act {
    Act::Both(updates, Box::new(last))
}

/// An agent that says how it is set up: no service and no history.
pub(crate) fn agent(act: Act) -> ActingAgent {
    ActingAgent::new(act).with_setup(AgentSetup::default())
}

pub(crate) fn says(text: &str) -> ActingAgent {
    agent(stream(vec![vec![Content::text(text)]]))
}

/// An agent that says these messages, one list in each run.
pub(crate) fn turns(turns: Vec<Vec<Message>>) -> ActingAgent {
    let mut acts = turns.into_iter().map(messages);
    let first = agent(acts.next().unwrap());
    acts.fold(first, ActingAgent::then)
}

/// The messages that the agent got in this run, in their JSON form.
pub(crate) fn input_of(agent: &ActingAgent, run: usize) -> Vec<Value> {
    let request = agent.requests().swap_remove(run);
    request.input.iter().map(|it| json!(it)).collect()
}

/// The contents of this type in messages.
pub(crate) fn contents_of(messages: &[Value], kind: &str) -> Vec<Value> {
    let contents = messages
        .iter()
        .flat_map(|it| it["contents"].as_array().unwrap());
    let contents = contents.filter(|content| content["type"] == kind);
    contents.cloned().collect()
}

/// A message of a user with these parts.
pub(crate) fn user(parts: Value) -> Value {
    json!({"type": "message", "role": "user", "content": parts})
}

pub(crate) fn source(agent: &ActingAgent) -> AgentSource<ResponsesRequest> {
    AgentSource::new(agent.clone()).unwrap()
}

/// A host for this agent whose sessions are in the memory.
pub(crate) fn host(agent: &ActingAgent) -> ResponsesHost {
    host_of(source(agent))
}

pub(crate) fn host_of(source: AgentSource<ResponsesRequest>) -> ResponsesHost {
    ResponsesHost::new(source)
        .responses(Arc::new(MemoryResponses::default()))
        .sessions(Arc::new(sessions::Sessions::default()))
}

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
    headers: HeaderMap,
}

impl Caller {
    pub(crate) fn new(host: impl Protocol, config: HostConfig) -> Self {
        Self::of(FoundryServer::from(config).with(host).unwrap())
    }

    pub(crate) fn of(server: FoundryServer) -> Self {
        Self::of_router(server.into_router())
    }

    pub(crate) fn of_router(router: Router) -> Self {
        Self {
            router,
            headers: HeaderMap::new(),
        }
    }

    pub(crate) fn local(host: impl Protocol) -> Self {
        Self::new(host, local())
    }

    /// A caller in the service.
    pub(crate) fn hosted(host: impl Protocol) -> Self {
        Self::new(host, hosted("sandbox-1"))
            .as_user("user-1")
            .with_header("x-agent-foundry-call-id", "call-1")
    }

    pub(crate) fn with_header(&self, name: &'static str, value: &str) -> Self {
        let mut caller = self.clone();
        let value = HeaderValue::from_str(value).unwrap();
        caller.headers.insert(name, value);
        caller
    }

    pub(crate) fn as_user(&self, user: &str) -> Self {
        self.with_header("x-agent-user-id", user)
    }

    pub(crate) async fn ask(&self, method: &str, path: &str, body: impl Into<Body>) -> Response {
        let mut request = Request::builder().method(method).uri(path);
        request.headers_mut().unwrap().clone_from(&self.headers);
        let request = request.body(body.into()).unwrap();
        in_time(self.router.clone().oneshot(request)).await.unwrap()
    }

    /// Sends a request and gives the answer before anybody reads it.
    pub(crate) async fn open(&self, body: &Value) -> Response {
        self.ask("POST", "/responses", body.to_string()).await
    }

    pub(crate) async fn send(&self, body: Value) -> Reply {
        read(self.open(&body).await).await
    }

    pub(crate) async fn get(&self, path: &str) -> Reply {
        read(self.ask("GET", path, Body::empty()).await).await
    }

    /// Says a text.
    pub(crate) async fn say(&self, text: &str, is_stream: bool) -> Reply {
        self.send(ask(text, is_stream)).await
    }

    /// Says a text with more fields of the request.
    pub(crate) async fn say_with(&self, text: &str, is_stream: bool, more: Value) -> Reply {
        let mut body = map(ask(text, is_stream));
        body.extend(map(more));
        self.send(Value::Object(body)).await
    }

    /// Says a text after an answer.
    pub(crate) async fn follow(&self, text: &str, is_stream: bool, reply: &Reply) -> Reply {
        let more = json!({"previous_response_id": reply.id()});
        self.say_with(text, is_stream, more).await
    }

    /// Asks for an answer again and again until it ended.
    pub(crate) async fn until_done(&self, id: &str) -> Value {
        in_time(async {
            loop {
                let answer = self.get(&format!("/responses/{id}")).await.json();
                if !matches!(answer["status"].as_str(), Some("in_progress" | "queued")) {
                    return answer;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
    }
}

/// The page where the person gives the consent of [`consent`].
pub(crate) const CONSENT_LINK: &str = "https://test.consent.azure-apihub.net/auth";

/// An error that a person can remove with a consent.
pub(crate) fn consent() -> Error {
    let request = content(json!({
        "type": "oauth_consent_request",
        "consent_link": CONSENT_LINK,
        "additional_properties": {"server_label": "Foundry Toolbox"},
    }));
    Error::new(ErrorKind::UserInputRequired, "consent required").with_detail(vec![request])
}

/// Puts questions of tools into a session, as a run does it that waits for a person.
pub(crate) fn ask_in(session: &Session, questions: &[Content]) {
    let record = map(json!({"pending_approval_requests": questions}));
    session.set(keys::APPROVALS, record);
}

/// Telemetry with or without private data.
pub(crate) fn telemetry(is_sensitive: bool) -> Telemetry {
    let value = is_sensitive.to_string();
    let variables = [
        ("ENABLE_INSTRUMENTATION", "true"),
        ("ENABLE_SENSITIVE_DATA", value.as_str()),
    ];
    Recorder::default().telemetry(&variables).unwrap()
}

/// The body of a request.
pub(crate) fn ask(text: &str, is_stream: bool) -> Value {
    json!({"model": "test-model", "input": text, "stream": is_stream})
}

/// A store for answers that a test can share between two servers.
pub(crate) fn answers() -> Arc<dyn ResponseStore> {
    Arc::new(MemoryResponses::default())
}

/// A parser that also takes attachments with a `gs:` address.
pub(crate) fn parse_gs(host: ResponsesHost) -> ResponsesHost {
    host.parse_input(|request| async move {
        let schemes = UriPolicy::only(["data", "file", "https", "gs"])?;
        let filter = InputFilter::default().uris(schemes);
        Ok(ParsedAgentRequest::new(request.input_messages(&filter)?))
    })
}

/// A parser that takes the whole input.
pub(crate) fn parse(host: ResponsesHost) -> ResponsesHost {
    parse_with(host, |_| Ok(ChatOptions::default()))
}

/// A parser that takes the whole input and these options.
pub(crate) fn parse_with(
    host: ResponsesHost,
    options: impl Fn(&ResponsesRequest) -> Result<ChatOptions> + Clone + Send + Sync + 'static,
) -> ResponsesHost {
    host.parse_input(move |request| {
        let options = options.clone();
        async move {
            let messages = request.input_messages(&InputFilter::default())?;
            Ok(ParsedAgentRequest::new(messages).with_options(options(&request)?))
        }
    })
}
