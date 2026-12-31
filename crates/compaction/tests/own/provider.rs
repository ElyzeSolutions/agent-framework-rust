//! The history that a session stores.

use std::sync::Arc;

use agent_framework_compaction::{CompactionProvider, SlidingWindowStrategy};
use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::{AgentResponse, ErrorKind, Message, Result};
use agent_framework_core::{BoxFuture, CompactionStrategy, ContextProvider, Session, Turn};
use serde_json::{Value, json};

use crate::logs::logs_of;

/// Changes the session while it works, as a second run can do it, and then works like a window.
struct Interrupted {
    session: Session,
    change: fn(&mut Vec<Value>),
}

impl CompactionStrategy for Interrupted {
    fn name(&self) -> &'static str {
        "Interrupted"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        let update = self.session.update::<Value, _>("in_memory", |state| {
            (self.change)(state["messages"].as_array_mut().unwrap());
        });
        Box::pin(async move {
            update?;
            Ok(window().compact_now(messages))
        })
    }
}

fn window() -> SlidingWindowStrategy {
    SlidingWindowStrategy::new(1).unwrap()
}

fn session() -> Session {
    let session = Session::new();
    let messages = [Message::user("a"), Message::user("b")];
    session.set("in_memory", json!({"messages": messages, "cursor": 7}));
    session
}

async fn end_run(session: &Session, strategy: impl CompactionStrategy + 'static) -> Result<()> {
    let mut turn = Turn::default();
    turn.session = session.clone();
    let provider = CompactionProvider::new().with_after(Arc::new(strategy));
    provider
        .after_run(&turn.finish(AgentResponse::default()))
        .await
}

fn state(session: &Session) -> Value {
    session.get("in_memory").unwrap().unwrap()
}

/// The text of each stored message, and whether it is hidden.
fn stored(session: &Session) -> Vec<(String, bool)> {
    let state = state(session);
    let messages = state["messages"].as_array().unwrap().iter();
    messages
        .map(|message| {
            let text = message["contents"][0]["text"].as_str().unwrap().to_owned();
            (text, message["additional_properties"]["_excluded"] == true)
        })
        .collect()
}

fn expected(messages: &[(&str, bool)]) -> Vec<(String, bool)> {
    messages
        .iter()
        .map(|(text, is_hidden)| ((*text).to_owned(), *is_hidden))
        .collect()
}

#[tokio::test]
async fn the_step_after_a_run_keeps_all_other_values() {
    let session = session();
    end_run(&session, window()).await.unwrap();
    assert_eq!(state(&session)["cursor"], 7);
    assert_eq!(stored(&session), expected(&[("a", true), ("b", false)]));
    let first = state(&session);
    end_run(&session, window()).await.unwrap();
    assert_eq!(state(&session), first);
}

#[tokio::test]
async fn a_message_that_comes_during_the_step_is_not_lost() {
    let session = session();
    let change = |messages: &mut Vec<Value>| {
        messages.push(serde_json::to_value(Message::user("c")).unwrap());
    };
    end_run(
        &session,
        Interrupted {
            session: session.clone(),
            change,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        stored(&session),
        expected(&[("a", true), ("b", false), ("c", false)])
    );
}

#[test]
fn a_history_that_somebody_replaced_stays_as_it_is() {
    let session = session();
    let change = |messages: &mut Vec<Value>| {
        *messages = vec![serde_json::to_value(Message::user("new")).unwrap()];
    };
    let work = end_run(
        &session,
        Interrupted {
            session: session.clone(),
            change,
        },
    );
    let (answer, lines) = logs_of(work);
    answer.unwrap();
    assert_eq!(stored(&session), expected(&[("new", false)]));
    assert!(
        lines
            .iter()
            .any(|line| line.message().contains("changed during its compaction"))
    );
}

#[tokio::test]
async fn an_unreadable_history_is_an_error_and_stays() {
    let session = Session::new();
    session.set("in_memory", json!({"messages": [5]}));
    let error = end_run(&session, window()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Storage);
    assert_eq!(state(&session), json!({"messages": [5]}));
}
