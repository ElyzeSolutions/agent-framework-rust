//! Work in the background at the service of a model.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{
    AgentResponse, Content, ContinuationToken, FinishReason, JsonMap, Message,
};
use agent_framework_core::{AgentSetup, RunRequest, Session};
use agent_framework_foundry_hosting_responses::{
    BackgroundSource, HistorySource, ResponseStore, ResponsesHost,
};
use agent_framework_testkit::{Act, ActingAgent};
use serde_json::{Value, json};

use super::crash::crash;
use super::sessions::Sessions;
use super::{Caller, answers, host_of, map, source};

pub(crate) const ID: &str = "caresp_0123456789abcdef00outer0outer0outer0outer0outer012";
pub(crate) const TALK: &str = "conv_0123456789abcdef00talks0talks0talks0talks0talks012";
pub(crate) const TOKEN: &str = "private-provider-token";
pub(crate) const THREAD: &str = "private-service-thread";
/// The place in a session for work at the service.
pub(crate) const WORK: &str = "_foundry_provider_background";
pub(crate) const CLAIM: &str = "_foundry_conversation_claim";
pub(crate) const COMMITTED: &str = "_foundry_conversation_committed";

/// The stores of a host whose agent works at the service of the model. They live longer than a server.
#[derive(Clone)]
pub(crate) struct Work {
    pub(crate) agent: ActingAgent,
    pub(crate) sessions: Sessions,
    pub(crate) store: Arc<dyn ResponseStore>,
}

impl Work {
    pub(crate) fn new(act: Act) -> Self {
        let agent = ActingAgent::new(act).with_setup(AgentSetup {
            service_stores: true,
            ..AgentSetup::default()
        });
        Self {
            agent,
            sessions: Sessions::default(),
            store: answers(),
        }
    }

    pub(crate) fn host(&self) -> ResponsesHost {
        host_of(source(&self.agent))
            .history(HistorySource::InferenceService)
            .background(BackgroundSource::InferenceService)
            .recover_background()
            .sessions(Arc::new(self.sessions.clone()))
            .responses(Arc::clone(&self.store))
            .shutdown_grace(Duration::ZERO)
    }

    pub(crate) fn caller(&self) -> Caller {
        Caller::local(self.host()).with_header("x-agent-response-id", ID)
    }

    /// Starts the work and waits for its end.
    pub(crate) async fn run(&self, more: Value) -> Value {
        let caller = self.caller();
        start(&caller, more).await;
        caller.until_done(ID).await
    }

    /// The state of the work in the saved session.
    pub(crate) fn state(&self) -> Option<Value> {
        self.sessions.state(ID, WORK)
    }

    pub(crate) fn has_token(&self) -> bool {
        self.state().is_some()
    }

    /// A value in the session at the end of the conversation.
    pub(crate) fn head(&self, name: &str) -> Option<Value> {
        self.sessions.state(TALK, name)
    }
}

/// Starts work in the background.
pub(crate) async fn start(caller: &Caller, more: Value) {
    let mut body = map(json!({"store": true, "background": true}));
    body.extend(map(more));
    let reply = caller.say_with("hello", false, Value::Object(body)).await;
    assert_eq!(reply.id(), ID);
}

/// The first answer of the service: only the name of the work.
pub(crate) fn begun() -> AgentResponse {
    AgentResponse {
        continuation_token: Some(ContinuationToken(token())),
        ..AgentResponse::default()
    }
}

pub(crate) fn token() -> JsonMap {
    map(json!({"response_id": TOKEN}))
}

pub(crate) fn is_first(request: &RunRequest) -> bool {
    request.options.continuation_token.is_none()
}

pub(crate) fn session(request: &RunRequest) -> &Session {
    request.session.as_ref().unwrap()
}

/// The service has the conversation now.
pub(crate) fn keep_thread(request: &RunRequest) {
    session(request).set_service_id(Some(json!(THREAD)));
}

pub(crate) fn say(answer: AgentResponse) -> Act {
    Act::Say(Box::new(answer))
}

pub(crate) fn texts(text: &str) -> AgentResponse {
    AgentResponse::new(vec![Message::assistant(text)])
}

/// Begins the work, and gives this answer when the host asks again.
pub(crate) fn later(answer: AgentResponse) -> Act {
    Act::decide(move |request| {
        if is_first(request) {
            return say(begun());
        }
        keep_thread(request);
        say(answer.clone())
    })
}

/// Gives this answer at once.
pub(crate) fn at_once(answer: AgentResponse) -> Act {
    Act::decide(move |request| {
        keep_thread(request);
        say(answer.clone())
    })
}

pub(crate) fn usage(counts: Value) -> Content {
    super::content(json!({"type": "usage", "usage_details": counts}))
}

pub(crate) fn assert_done(answer: &Value) {
    assert_eq!(answer["status"], "completed", "{answer}");
}

pub(crate) fn assert_failed(answer: &Value, text: &str) {
    assert_eq!(answer["status"], "failed", "{answer}");
    let message = answer["error"]["message"].as_str().unwrap();
    assert!(message.contains(text), "{message}");
}

pub(crate) fn reason(name: &'static str) -> FinishReason {
    FinishReason::from(name)
}

/// Loses a server with this host at the first moment when `is_time` is true.
pub(crate) async fn lose(
    work: &Work,
    host: ResponsesHost,
    more: Value,
    is_time: fn(&Work) -> bool,
) {
    let seen = work.clone();
    let work = move || async move {
        let caller = Caller::local(host).with_header("x-agent-response-id", ID);
        start(&caller, more).await;
    };
    crash(work, move || is_time(&seen)).await;
}
