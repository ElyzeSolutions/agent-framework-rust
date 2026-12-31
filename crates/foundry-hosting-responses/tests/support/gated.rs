//! Hosts whose run waits at the input `first`.

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Message};
use agent_framework_foundry_hosting::Protocol;
use agent_framework_foundry_hosting_responses::{HistorySource, ResponseStore};
use agent_framework_testkit::{Act, ActingAgent};
use agent_framework_workflows::{Context, DataValue, Executor};
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use super::flows::{Flows, Notes, broken, flow};
use super::sessions::{Sessions, until};
use super::{Caller, Reply, answers, host, map, updates_of};

/// A run with this input fails.
pub(crate) const FAILING: &str = "fail";

/// A host, the inputs of its runs, and the gate of the input `first`.
pub(crate) struct Gated {
    pub(crate) caller: Caller,
    pub(crate) runs: Notes,
    pub(crate) gate: Arc<Semaphore>,
}

fn known(caller: &Caller) -> Caller {
    let caller = caller.as_user("user");
    caller.with_header("x-agent-foundry-call-id", "call")
}

impl Gated {
    /// The host of an agent.
    pub(crate) fn agent() -> Self {
        Self::agent_with(answers())
    }

    /// The host of an agent with these answers.
    pub(crate) fn agent_with(store: Arc<dyn ResponseStore>) -> Self {
        let (runs, gate) = (Notes::default(), Arc::new(Semaphore::new(0)));
        let (seen, waits) = (runs.clone(), Arc::clone(&gate));
        let agent = ActingAgent::new(Act::decide(move |request| {
            let text = request.input.last().map_or_default(Message::text);
            seen.add(text.clone());
            let done = Act::Stream(updates_of(vec![Message::assistant("done")]));
            match text.as_str() {
                "first" => Act::Gate(vec![], Arc::clone(&waits), Box::new(done)),
                FAILING => Act::Break(vec![], Error::new(ErrorKind::Agent, "no more")),
                _ => done,
            }
        }));
        let host = host(&agent).history(HistorySource::Agent);
        let host = host.sessions(Arc::new(Sessions::default()));
        Self::of(host.responses(store), runs, gate)
    }

    /// The host of a workflow.
    pub(crate) fn workflow() -> Self {
        let (flows, runs, gate) = Self::flows();
        Self::of(flows.host(), runs, gate)
    }

    /// The workflows, so that a test can have two servers for them.
    pub(crate) fn flows() -> (Flows, Notes, Arc<Semaphore>) {
        let (runs, gate) = (Notes::default(), Arc::new(Semaphore::new(0)));
        let (seen, waits) = (runs.clone(), Arc::clone(&gate));
        let flows = Flows::new(move || {
            let (seen, waits) = (seen.clone(), Arc::clone(&waits));
            let step = move |text: String, ctx: Context<(), DataValue>| {
                seen.add(text.clone());
                let waits = Arc::clone(&waits);
                async move {
                    if text == "first" {
                        waits.acquire().await?.forget();
                    }
                    if text == FAILING {
                        return Err(broken("no more").into());
                    }
                    ctx.output(DataValue::new("done".to_owned()));
                    Ok(())
                }
            };
            flow(&Executor::function("gated", step).unwrap())
        });
        (flows, runs, gate)
    }

    pub(crate) fn both() -> [Self; 2] {
        [Self::agent(), Self::workflow()]
    }

    pub(crate) fn of(host: impl Protocol, runs: Notes, gate: Arc<Semaphore>) -> Self {
        Self {
            caller: known(&Caller::local(host)),
            runs,
            gate,
        }
    }

    pub(crate) async fn post(&self, text: &str, more: Value) -> Reply {
        let mut body = map(json!({"input": text, "agent_session_id": "sandbox"}));
        body.extend(map(more));
        self.caller.send(Value::Object(body)).await
    }

    /// Waits until so many runs began.
    pub(crate) async fn started(&self, count: usize) {
        until(|| self.runs.len() == count).await;
    }

    pub(crate) fn open(&self) {
        self.gate.add_permits(1);
    }
}

/// The refusal of a second request for a conversation.
pub(crate) fn assert_locked(reply: &Reply) {
    assert_eq!(reply.status, 400, "{reply:?}");
    let body = reply.json();
    let mut error = body["error"].as_object().unwrap().clone();
    error.remove("additionalInfo");
    assert_eq!(
        Value::Object(error),
        json!({
            "message": LOCKED, "type": "invalid_request_error", "param": "conversation",
            "code": "conversation_locked",
        })
    );
}

pub(crate) const LOCKED: &str =
    "Another process is currently operating on this conversation. Please retry in a few seconds.";
