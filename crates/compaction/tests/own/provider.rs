//! The history that a session stores.

use std::sync::{Arc, Mutex};

use agent_framework_compaction::{
    CompactionProvider, SlidingWindowStrategy, SummarizationStrategy,
};
use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::{AgentResponse, ErrorKind, Message, Result};
use agent_framework_core::{BoxFuture, CompactionStrategy, ContextProvider, Session, Turn};
use serde_json::{Value, json};

use crate::client::FakeClient;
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

/// Replaces all messages by one, or only adds one.
struct Digest {
    text: &'static str,
    replaces: bool,
}

impl CompactionStrategy for Digest {
    fn name(&self) -> &'static str {
        "Digest"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        let id = format!("summary-{}", self.text);
        if self.replaces {
            for entry in messages.entries_mut() {
                if !entry.is_excluded() {
                    let group = entry.marks.group.as_mut().unwrap();
                    group.summarized_by = Some(id.clone());
                    entry.marks.exclude("digest");
                }
            }
        }
        let mut summary = Message::assistant(self.text);
        summary.message_id = Some(id);
        messages.insert(0, summary);
        Box::pin(std::future::ready(Ok(true)))
    }
}

async fn digest(turn: &mut Turn, id: &str, text: &'static str, replaces: bool) {
    let strategy = Arc::new(Digest { text, replaces });
    let provider = CompactionProvider::new().with_id(id).with_before(strategy);
    provider.before_run(turn).await.unwrap();
}

/// The first message of the context, and the texts of its originals.
fn first(turn: &Turn) -> (String, Option<Vec<(String, String)>>) {
    let (id, messages) = &turn.context()[0];
    let originals = turn.replaced(id, &messages[0]).map(|originals| {
        let texts = originals.iter();
        texts
            .map(|(id, message)| (id.to_string(), message.text()))
            .collect()
    });
    (messages[0].text(), originals)
}

#[tokio::test]
async fn a_summary_names_its_first_originals_also_after_two_steps() {
    let mut turn = Turn::default();
    turn.add_messages("a", [Message::user("one")]);
    turn.add_messages("b", [Message::user("two")]);
    assert_eq!(first(&turn), ("one".to_owned(), None));

    let originals = [("a", "one"), ("b", "two")];
    let originals = originals.map(|(id, text)| (id.to_owned(), text.to_owned()));
    for (id, text) in [("compaction-1", "first"), ("compaction-2", "second")] {
        digest(&mut turn, id, text, true).await;
        assert_eq!(first(&turn), (text.to_owned(), Some(originals.to_vec())));
    }

    // Nobody knows where a text without originals comes from, and also not the summary of it.
    digest(&mut turn, "compaction-3", "note", false).await;
    assert_eq!(first(&turn), ("note".to_owned(), Some(Vec::new())));
    digest(&mut turn, "compaction-4", "all", true).await;
    assert_eq!(first(&turn), ("all".to_owned(), Some(Vec::new())));
}

/// The summaries that a listener hears of after a run, each one with the texts of the messages that it takes the place of.
async fn heard(session: &Session) -> Vec<(String, Vec<String>)> {
    let heard = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&heard);
    let mut turn = Turn::default();
    turn.session = session.clone();
    turn.on_stored_summary(move |_, summary, originals| {
        let originals = originals.iter().map(|one| one.text()).collect();
        seen.lock().unwrap().push((summary.text(), originals));
        Ok(())
    });
    let strategy = SummarizationStrategy::new(FakeClient::saying("digest"));
    let strategy = strategy.with_target_count(1).unwrap().with_threshold(0);
    let provider = CompactionProvider::new().with_after(Arc::new(strategy));
    let turn = turn.finish(AgentResponse::default());
    provider.after_run(&turn).await.unwrap();
    heard.lock().unwrap().clone()
}

/// Somebody else can write into a store that a message is a summary of others. Nobody hears of it.
#[tokio::test]
async fn only_a_new_summary_is_told() {
    let session = session();
    let told = heard(&session).await;
    let [(summary, originals)] = &told[..] else {
        panic!("not one summary: {told:?}");
    };
    assert!(summary.contains("digest"), "{summary}");
    assert_eq!(originals, &["a"]);
    // The next run finds this summary in the store, with all its marks.
    let told = heard(&session).await;
    assert!(
        told.iter()
            .all(|(_, originals)| !originals.contains(&"a".to_owned())),
        "{told:?}"
    );
}
