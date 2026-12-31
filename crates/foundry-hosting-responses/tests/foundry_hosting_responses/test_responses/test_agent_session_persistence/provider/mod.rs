//! Work in the background at the service of the model.

mod answers;
mod errors;
mod recovery;
mod talks;
mod tools;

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

use crate::support::sessions::Sessions;
use crate::support::{Caller, answers, host_of, map, source};

pub(in crate::test_responses) const ID: &str =
    "caresp_0123456789abcdef00outer0outer0outer0outer0outer012";
const TALK: &str = "conv_0123456789abcdef00talks0talks0talks0talks0talks012";
const TOKEN: &str = "private-provider-token";
const THREAD: &str = "private-service-thread";
/// The place in a session for work at the service.
pub(in crate::test_responses) const WORK: &str = "_foundry_provider_background";
const CLAIM: &str = "_foundry_conversation_claim";
const COMMITTED: &str = "_foundry_conversation_committed";

/// The stores of a host whose agent works at the service of the model. They live longer than a server.
#[derive(Clone)]
pub(in crate::test_responses) struct Work {
    agent: ActingAgent,
    pub(in crate::test_responses) sessions: Sessions,
    store: Arc<dyn ResponseStore>,
}

impl Work {
    pub(in crate::test_responses) fn new(act: Act) -> Self {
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

    pub(in crate::test_responses) fn host(&self) -> ResponsesHost {
        host_of(source(&self.agent))
            .history(HistorySource::InferenceService)
            .background(BackgroundSource::InferenceService)
            .recover_background()
            .sessions(Arc::new(self.sessions.clone()))
            .responses(Arc::clone(&self.store))
            .shutdown_grace(Duration::ZERO)
    }

    pub(in crate::test_responses) fn caller(&self) -> Caller {
        Caller::local(self.host()).with_header("x-agent-response-id", ID)
    }

    /// Starts the work and waits for its end.
    pub(in crate::test_responses) async fn run(&self, more: Value) -> Value {
        let caller = self.caller();
        start(&caller, more).await;
        caller.until_done(ID).await
    }

    /// The state of the work in the saved session.
    pub(in crate::test_responses) fn state(&self) -> Option<Value> {
        self.sessions.state(ID, WORK)
    }

    fn has_token(&self) -> bool {
        self.state().is_some()
    }

    /// A value in the session at the end of the conversation.
    fn head(&self, name: &str) -> Option<Value> {
        self.sessions.state(TALK, name)
    }
}

/// Starts work in the background.
pub(in crate::test_responses) async fn start(caller: &Caller, more: Value) {
    let mut body = map(json!({"store": true, "background": true}));
    body.extend(map(more));
    let reply = caller.say_with("hello", false, Value::Object(body)).await;
    assert_eq!(reply.id(), ID);
}

/// The first answer of the service: only the name of the work.
pub(in crate::test_responses) fn begun() -> AgentResponse {
    AgentResponse {
        continuation_token: Some(ContinuationToken(token())),
        ..AgentResponse::default()
    }
}

fn token() -> JsonMap {
    map(json!({"response_id": TOKEN}))
}

pub(in crate::test_responses) fn is_first(request: &RunRequest) -> bool {
    request.options.continuation_token.is_none()
}

pub(in crate::test_responses) fn session(request: &RunRequest) -> &Session {
    request.session.as_ref().unwrap()
}

/// The service has the conversation now.
fn keep_thread(request: &RunRequest) {
    session(request).set_service_id(Some(json!(THREAD)));
}

pub(in crate::test_responses) fn say(answer: AgentResponse) -> Act {
    Act::Say(Box::new(answer))
}

pub(in crate::test_responses) fn texts(text: &str) -> AgentResponse {
    AgentResponse::new(vec![Message::assistant(text)])
}

/// Begins the work, and gives this answer when the host asks again.
fn later(answer: AgentResponse) -> Act {
    Act::decide(move |request| {
        if is_first(request) {
            return say(begun());
        }
        keep_thread(request);
        say(answer.clone())
    })
}

/// Gives this answer at once.
fn at_once(answer: AgentResponse) -> Act {
    Act::decide(move |request| {
        keep_thread(request);
        say(answer.clone())
    })
}

fn usage(counts: Value) -> Content {
    crate::support::content(json!({"type": "usage", "usage_details": counts}))
}

pub(in crate::test_responses) fn assert_done(answer: &Value) {
    assert_eq!(answer["status"], "completed", "{answer}");
}

fn assert_failed(answer: &Value, text: &str) {
    assert_eq!(answer["status"], "failed", "{answer}");
    let message = answer["error"]["message"].as_str().unwrap();
    assert!(message.contains(text), "{message}");
}

fn reason(name: &'static str) -> FinishReason {
    FinishReason::from(name)
}
