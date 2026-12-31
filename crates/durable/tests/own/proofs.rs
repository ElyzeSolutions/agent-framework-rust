//! The proofs of finished turns have a limit, and a request from before that limit does not run again.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use agent_framework_agent::ChatAgent;
use agent_framework_core::Clock as _;
use agent_framework_core::types::AgentResponse;
use agent_framework_durable::durabletask::EntityId;
use agent_framework_durable::retention::SCHEDULER_STATE_LIMIT;
use agent_framework_durable::worker::{EntityCall, EntityHandler, StateWrite};
use agent_framework_durable::{DurableAgent, ProofLimit, SessionState, Tasks};
use agent_framework_testkit::{FakeClient, ManualClock, in_time};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

const HOUR: Duration = Duration::from_hours(1);

/// An agent with its conversation.
struct Desk {
    agent: DurableAgent,
    client: FakeClient,
    clock: ManualClock,
    state: Option<String>,
}

fn write(at: SystemTime) -> String {
    DateTime::<Utc>::from(at).to_rfc3339()
}

impl Desk {
    fn open(limit: ProofLimit) -> Self {
        let client = FakeClient::default();
        let clock = ManualClock::new();
        let agent = ChatAgent::builder(client.clone()).name("agent");
        let agent = DurableAgent::new(Arc::new(agent.build().unwrap())).unwrap();
        let agent = agent
            .with_proof_limit(limit)
            .with_clock(Arc::new(clock.clone()));
        Self {
            agent,
            client,
            clock,
            state: None,
        }
    }

    async fn ask(&mut self, id: &str, at: Option<SystemTime>) -> AgentResponse {
        let request = json!({"message": "go", "correlationId": id, "created_at": at.map(write)});
        let entity = EntityId::new("dafx-agent", "session").unwrap();
        let mut call = EntityCall::new(entity, "run", Some(request));
        call.state.clone_from(&self.state);
        let reply = in_time(self.agent.call(call)).await.unwrap();
        if let StateWrite::Replace(state) = reply.state {
            self.state = Some(state);
        }
        serde_json::from_value(reply.result.unwrap()).unwrap()
    }

    async fn ask_now(&mut self, id: &str) -> AgentResponse {
        self.ask(id, Some(self.clock.wall())).await
    }

    fn json(&self) -> Value {
        serde_json::from_str(self.state.as_ref().unwrap()).unwrap()
    }

    /// The turns with a proof.
    fn proofs(&self) -> Vec<String> {
        let json = self.json();
        let receipts = json["data"]["completionReceipts"].as_object().unwrap();
        let mut turns: Vec<_> = receipts.keys().cloned().collect();
        turns.sort_unstable();
        turns
    }
}

/// The state after so many turns, one each minute, as a program without a limit wrote it.
fn long(turns: u32, end: SystemTime) -> String {
    let receipts = (0..turns).map(|turn| {
        let id = format!("00000000-0000-4000-8000-{turn:012}");
        let at = end - Duration::from_mins((turns - turn).into());
        let over = write(at + Duration::from_mins(1));
        let receipt = json!({
            "correlationId": id, "outcome": "succeeded", "completedAt": write(at), "resultExpiresAt": over,
            "resultState": "unavailable", "resultUnavailableAt": over,
        });
        (id, receipt)
    });
    let receipts: serde_json::Map<_, _> = receipts.collect();
    let mut state = SessionState::new().into_json();
    state["data"]["completionReceipts"] = receipts.into();
    SessionState::from_json(state.clone()).unwrap();
    Value::from(state).to_string()
}

/// Without a limit the proofs alone are too large for the scheduler after this number of turns, and no turn can be saved any more.
#[tokio::test]
async fn a_conversation_with_5000_turns_takes_another_one() {
    let mut desk = Desk::open(ProofLimit::new());
    desk.state = Some(long(5_000, desk.clock.wall()));
    let limit = usize::try_from(SCHEDULER_STATE_LIMIT).unwrap();
    assert!(desk.state.as_ref().unwrap().len() > limit);
    desk.ask_now("new").await;
    assert_eq!(desk.client.calls(), 1);
    assert!(desk.state.as_ref().unwrap().len() < limit / 2);
    assert_eq!(desk.proofs().len(), 1_001);
    // The request of the first turn comes again.
    let old = desk.clock.wall() - Duration::from_mins(5_000);
    let id = "00000000-0000-4000-8000-000000000000";
    let answer = desk.ask(id, Some(old)).await;
    assert_eq!(answer.additional_properties["durable_status"], "error");
    assert_eq!(desk.client.calls(), 1);
}

/// The state grows with the turns up to the limit, and then no more.
#[tokio::test]
async fn the_number_of_proofs_stays_at_the_limit() {
    let mut desk = Desk::open(ProofLimit::new().with_count(20));
    for turn in 0..60 {
        desk.ask_now(&format!("t{turn:03}")).await;
        desk.clock.advance(Duration::from_mins(10));
    }
    let proofs = desk.proofs();
    // The limit counts the turns before the running one.
    assert_eq!(proofs.len(), 21);
    assert_eq!(proofs.iter().min().unwrap(), "t039");
}

/// A scheduler can give a request out again in the first hour, so a small number does not take these proofs.
#[tokio::test]
async fn a_young_proof_stays() {
    let mut desk = Desk::open(ProofLimit::new().with_count(1));
    for turn in ["a", "b", "c", "d"] {
        desk.ask_now(turn).await;
        desk.clock.advance(Duration::from_mins(25));
    }
    assert_eq!(desk.proofs().len(), 3);
    let calls = desk.client.calls();
    desk.ask_now("d").await;
    assert_eq!(desk.client.calls(), calls);
}

#[tokio::test]
async fn a_request_from_before_the_oldest_proof_gets_an_error() {
    let mut desk = Desk::open(ProofLimit::new().with_age(HOUR * 24));
    let first = desk.clock.wall();
    desk.ask_now("a").await;
    desk.clock.advance(HOUR * 24);
    desk.ask_now("b").await;
    assert_eq!(desk.proofs(), ["a", "b"]);
    desk.clock.advance(HOUR);
    desk.ask_now("c").await;
    assert_eq!(desk.proofs(), ["b", "c"]);
    assert_eq!(desk.client.calls(), 3);

    let talk = desk.json()["data"]["conversationHistory"].clone();
    // The clock of the caller was some minutes ahead.
    let at = first + Duration::from_mins(5);
    let answer = desk.ask("a", Some(at)).await;
    let text = serde_json::to_string(&answer).unwrap();
    assert!(text.contains("RequestTooOld"), "{text}");
    assert!(text.contains("older than the turns that the agent remembers"));
    assert_eq!(desk.client.calls(), 3);
    assert_eq!(desk.json()["data"]["conversationHistory"], talk);
    // A client that looks into the state finds the error too, and it stays the same.
    assert_eq!(desk.proofs(), ["a", "b", "c"]);
    desk.ask("a", Some(at)).await;
    assert_eq!(desk.client.calls(), 3);

    // A new request and one without a time run.
    desk.ask_now("d").await;
    desk.ask("e", None).await;
    assert_eq!(desk.client.calls(), 5);
}

/// A program that loses a proof by mistake must not save its state.
#[tokio::test]
async fn a_lost_proof_without_a_note_is_an_error() {
    let mut desk = Desk::open(ProofLimit::new().with_age(HOUR));
    let read =
        |desk: &Desk| SessionState::from_json(desk.json().as_object().unwrap().clone()).unwrap();
    desk.ask_now("a").await;
    let old = read(&desk);
    desk.clock.advance(HOUR * 2);
    desk.ask_now("b").await;
    let new = read(&desk);
    let now = |desk: &Desk| DateTime::<Utc>::from(desk.clock.wall());
    new.check_follows(&old, now(&desk)).unwrap();
    // At this time the proof was too young.
    let early = now(&desk) - Duration::from_mins(90);
    new.check_follows(&old, early).unwrap_err();
    let mut lost = new.clone().into_json();
    lost.remove("extensionData").unwrap();
    let lost = SessionState::from_json(lost).unwrap();
    lost.check_follows(&old, now(&desk)).unwrap_err();
    // The note itself must stay, too.
    lost.check_follows(&new, now(&desk)).unwrap_err();
}

#[test]
fn a_limit_below_the_time_of_the_scheduler_is_refused() {
    let minutes = ProofLimit::new().with_age(Duration::from_mins(59));
    for limit in [minutes, ProofLimit::new().with_count(0)] {
        let desk = Desk::open(limit);
        desk.agent.register(&mut Tasks::new()).unwrap_err();
    }
}
