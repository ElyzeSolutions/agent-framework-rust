//! One entity without a worker. Each operation reads the saved text, and the signals wait in a list.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use agent_framework_agent::ChatAgent;
use agent_framework_core::Clock;
use agent_framework_core::types::{Error, Result};
use agent_framework_durable::DurableAgent;
use agent_framework_durable::backend::EntitySignal;
use agent_framework_durable::durabletask::EntityId;
use agent_framework_durable::worker::{EntityCall, EntityHandler, EntityReply, Fault, StateWrite};
use agent_framework_testkit::{FakeClient, in_time, say};
use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Value, json};

pub const ENTITY: &str = "@dafx-agent@session";
pub const CHECK: &str = "CheckAndExpireResults";
pub const KEY: &str = "Microsoft.Agents.AI.DurableTask.resultExpiry";

pub async fn call(
    agent: &DurableAgent,
    state: Option<String>,
    operation: &str,
    input: Option<Value>,
) -> Result<EntityReply> {
    let entity = EntityId::new("dafx-agent", "session").unwrap();
    let mut call = EntityCall::new(entity, operation, input);
    call.state = state;
    in_time(agent.call(call))
        .await
        .map_err(|fault| match fault {
            Fault::Failed(error) => error,
            Fault::Redeliver => Error::other("nobody stopped the worker"),
        })
}

/// A clock that a test can also turn back.
#[derive(Clone)]
struct Hand(Arc<Mutex<DateTime<Utc>>>);

impl Clock for Hand {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn wall(&self) -> SystemTime {
        (*self.0.lock().unwrap()).into()
    }
}

/// An entity that removes its answers at the end of their time.
pub struct Entity {
    pub agent: DurableAgent,
    pub model: FakeClient,
    pub state: Option<Value>,
    pub signals: Vec<EntitySignal>,
    /// How often an operation wrote the state.
    pub writes: usize,
    clock: Hand,
}

impl Entity {
    /// The clock shows the start.
    pub fn new(state: Option<Value>) -> Self {
        let model = FakeClient::new((0..110).map(|_| say("response")));
        let agent = ChatAgent::builder(model.clone()).name("agent");
        let clock = Hand(Arc::new(Mutex::new(start())));
        let agent = DurableAgent::new(Arc::new(agent.build().unwrap())).unwrap();
        let agent = agent.with_clock(Arc::new(clock.clone()));
        Self {
            agent: agent.with_result_cleanup(true),
            model,
            state,
            signals: Vec::new(),
            writes: 0,
            clock,
        }
    }

    pub fn go_to(&self, at: DateTime<Utc>) {
        *self.clock.0.lock().unwrap() = at;
    }

    /// The minutes that an answer stays.
    pub fn keep(&mut self, minutes: u64) {
        let window = Duration::from_mins(minutes);
        self.agent = self.agent.clone().with_delivery_window(window);
    }

    pub async fn call(&mut self, operation: &str, input: Option<Value>) -> Result<Option<Value>> {
        let state = self.state.as_ref().map(Value::to_string);
        let reply = call(&self.agent, state, operation, input).await?;
        match reply.state {
            StateWrite::Keep => {}
            StateWrite::Replace(state) => {
                self.state = Some(serde_json::from_str(&state).unwrap());
                self.writes += 1;
            }
            StateWrite::Delete => {
                self.state = None;
                self.writes += 1;
            }
        }
        self.signals.extend(reply.signals);
        Ok(reply.result)
    }

    pub async fn try_run(&mut self, turn: &str) -> Result<Option<Value>> {
        let request = json!({"message": "request", "correlationId": turn});
        self.call("run", Some(request)).await
    }

    /// A turn whose answer stays for these minutes.
    pub async fn run(&mut self, turn: &str, minutes: u64) {
        self.keep(minutes);
        self.try_run(turn).await.unwrap();
    }

    /// The check without an input repairs a chain.
    pub async fn repair(&mut self) {
        self.call(CHECK, None).await.unwrap();
    }

    pub async fn deliver(&mut self, signal: &EntitySignal) {
        assert_eq!(signal.operation, CHECK);
        self.call(CHECK, signal.input.clone()).await.unwrap();
    }

    /// Delivers a check that must do nothing.
    pub async fn deliver_old(&mut self, input: Value) {
        let before = (self.state.clone(), self.writes, self.signals.len());
        let calls = self.model.calls();
        self.call(CHECK, Some(input)).await.unwrap();
        let after = (self.state.clone(), self.writes, self.signals.len());
        assert_eq!(after, before);
        assert_eq!(self.model.calls(), calls);
    }

    pub fn state(&mut self) -> &mut Value {
        self.state.as_mut().unwrap()
    }

    pub fn data(&self) -> &Value {
        &self.state.as_ref().unwrap()["data"]
    }

    pub fn receipt(&self, turn: &str) -> &Value {
        &self.data()["completionReceipts"][turn]
    }

    /// The turns whose answer is there.
    pub fn answers(&self) -> Vec<&str> {
        let answers = self.data()["terminalResults"].as_object().unwrap();
        let mut answers: Vec<_> = answers.keys().map(String::as_str).collect();
        answers.sort_unstable();
        answers
    }

    /// The input of the check that counts.
    pub fn pending(&self) -> Option<Value> {
        let saved = &self.state.as_ref().unwrap()["extensionData"][KEY];
        let token = saved["token"].as_str()?;
        Some(json!({
            "scheduledTime": saved["scheduledResultExpiryUtc"], "token": token, "entityId": saved["entityId"],
        }))
    }
}

pub fn start() -> DateTime<Utc> {
    "2026-09-12T00:00:00Z".parse().unwrap()
}

/// This many minutes after the start.
pub fn at(minutes: i64) -> DateTime<Utc> {
    start() + TimeDelta::minutes(minutes)
}

pub fn text(at: DateTime<Utc>) -> String {
    at.to_rfc3339()
}

pub fn time(value: &Value) -> DateTime<Utc> {
    value.as_str().unwrap().parse().unwrap()
}

/// When a signal comes.
pub fn due(signal: &EntitySignal) -> DateTime<Utc> {
    let due = signal.at.unwrap().into();
    let input = signal.input.as_ref().unwrap();
    assert_eq!(time(&input["scheduledTime"]), due);
    assert_eq!(input["entityId"], ENTITY);
    due
}

pub fn token(signal: &EntitySignal) -> &str {
    signal.input.as_ref().unwrap()["token"].as_str().unwrap()
}

/// A state with one finished turn `request`, as another program can write it.
pub fn imported(is_failed: bool, end: DateTime<Utc>) -> Value {
    let mut state = json!({"schemaVersion": "2.0.0", "data": {
        "conversationHistory": [{
            "$type": "response", "correlationId": "request", "createdAt": text(at(-2)),
            "messages": [{"role": "assistant", "contents": [{"$type": "text", "text": "not a delivery fallback"}]}],
        }],
        "terminalResults": {}, "completionReceipts": {},
        "expirationTimeUtc": text(at(2880)), "historyBinding": null,
        "session": {"continuation": "session"}, "ingestedPositions": {"producer": 2},
    }});
    add(&mut state, "request", is_failed, at(-2), Some(end));
    state["data"]["completionReceipts"]["request"]["future"] =
        json!({"flag": false, "value": null});
    state
}

/// Adds a finished turn.
pub fn add(
    state: &mut Value,
    turn: &str,
    is_failed: bool,
    done: DateTime<Utc>,
    end: Option<DateTime<Utc>>,
) {
    let outcome = if is_failed { "failed" } else { "succeeded" };
    let mut receipt = json!({"correlationId": turn, "outcome": outcome, "completedAt": text(done)});
    if let Some(end) = end {
        receipt["resultExpiresAt"] = text(end).into();
    }
    let mut result = receipt.clone();
    result["response"] = json!({"messages": [
        {"role": "assistant", "contents": [{"$type": "text", "text": "retained payload"}]},
    ]});
    if is_failed {
        result["error"] = json!({"code": "failed", "message": "failure"});
    }
    receipt["resultState"] = "available".into();
    state["data"]["terminalResults"][turn] = result;
    state["data"]["completionReceipts"][turn] = receipt;
}

/// The state of an older program.
pub fn old(version: &str) -> Value {
    json!({"schemaVersion": version, "data": {"conversationHistory": []}})
}
