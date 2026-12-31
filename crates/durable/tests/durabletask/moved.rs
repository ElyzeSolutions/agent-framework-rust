//! A new entity that takes the conversation of an old program.

use agent_framework_core::History;
use agent_framework_core::types::AgentResponse;
use agent_framework_testkit::{FakeClient, say};
use serde_json::{Value, json};

use crate::host::{Host, chat};
use crate::migration::{SESSION, digest, turns};
use crate::service::{Store, builder, durable, saved_session};

pub const DESTINATION: &str = "@dafx-review@dest-session";
pub const EMPTY: &str = "destination must be empty";
pub const WRONG_SESSION: &str = "Committed migration session binding is invalid";

/// All fields of a move that a program notes.
pub const BINDING: [&str; 7] = [
    "id",
    "sourceDigest",
    "sourceSessionId",
    "ownershipTransferId",
    "createdAt",
    "requestDigest",
    "destinationSessionId",
];

pub fn migrated() -> Value {
    json!({"status": "migrated", "migrationId": "migration-1", "sessionId": DESTINATION})
}

pub fn order(source: &Value) -> Value {
    json!({
        "source": source,
        "sourceDigest": digest(source),
        "sourceSessionId": SESSION,
        "destinationSessionId": DESTINATION,
        "migrationId": "migration-1",
        "ownershipTransferId": "transfer-1",
    })
}

/// An order with the proof of these turns.
pub fn proven_order(source: &Value, results: &[Value]) -> Value {
    let mut order = order(source);
    order["completionEvidence"] = turns(source, results);
    order
}

/// A state without a conversation.
pub fn nothing() -> Value {
    crate::state::empty("1.1.0")
}

/// The new program after a start. All it knows is the saved state.
pub struct Program {
    pub host: Host,
    pub client: FakeClient,
    pub store: Store,
}

impl Program {
    /// Its messages are in a store outside of the state.
    pub fn new(saved: Option<Value>) -> Self {
        let client = FakeClient::new(["reply-1", "reply-2"].map(say));
        let store = Store::new("external");
        let agent = durable(builder(&client).provider(History::new(store.clone())));
        Self::of(Host::of(agent, "dest-session"), client, store, saved)
    }

    /// Its messages are in the state.
    pub fn local(saved: Option<Value>) -> Self {
        let client = FakeClient::new(["reply-1", "reply-2"].map(say));
        let host = Host::of(chat(&client), "dest-session");
        Self::of(host, client, Store::new("unused"), saved)
    }

    fn of(mut host: Host, client: FakeClient, store: Store, saved: Option<Value>) -> Self {
        host.saved = saved.map(|state| state.to_string());
        Self {
            host,
            client,
            store,
        }
    }

    /// A program that just took this state.
    pub async fn after(order: &Value) -> Self {
        let mut program = Self::new(None);
        program.take(order).await;
        assert_eq!(program.host.writes, 1);
        program
    }

    /// The same state in a new process.
    pub fn restarted(&self) -> Self {
        Self::new(Some(self.host.raw()))
    }

    pub async fn take(&mut self, order: &Value) {
        let result = self.host.call("migrate", Some(order.clone())).await;
        assert_eq!(result.unwrap(), Some(migrated()));
    }

    /// Takes the same order again: nothing changes.
    pub async fn take_again(&mut self, order: &Value) {
        let (saved, writes) = (self.host.saved.clone(), self.host.writes);
        self.take(order).await;
        assert_eq!((&self.host.saved, self.host.writes), (&saved, writes));
    }

    /// An operation that must fail with this text before it changes or asks anything.
    pub async fn refuse(&mut self, operation: &str, input: Option<Value>, text: &str) {
        let (saved, writes) = (self.host.saved.clone(), self.host.writes);
        let error = self.host.call(operation, input).await.unwrap_err();
        assert!(error.to_string().contains(text), "{operation}: {error}");
        assert_eq!((&self.host.saved, self.host.writes), (&saved, writes));
        self.check_idle();
    }

    pub async fn refuse_turn(&mut self, text: &str) {
        let turn = json!({"message": "question", "correlationId": "refused"});
        self.refuse("run", Some(turn), text).await;
    }

    pub async fn say(&mut self, turn: &str) -> AgentResponse {
        self.host.say("follow-up", turn).await
    }

    /// Neither the model nor the store of the program had a call.
    pub fn check_idle(&self) {
        assert_eq!(self.client.calls(), 0);
        assert_eq!(self.store.calls.lock().unwrap().len(), 0);
    }

    /// The store had one turn, under the id of the old session.
    pub fn check_old_session(&self) {
        let expected = [format!("load {SESSION}"), format!("save {SESSION}")];
        assert_eq!(*self.store.calls.lock().unwrap(), expected);
        assert_eq!(saved_session(&self.host)["session_id"], SESSION);
    }

    pub fn data(&self) -> Value {
        self.host.raw()["data"].clone()
    }
}

/// A state with a move that this change made wrong.
pub async fn with_binding(change: impl FnOnce(&mut Value)) -> Value {
    let mut raw = Program::after(&order(&nothing())).await.host.raw();
    change(&mut raw["data"]["migration"]);
    raw
}
