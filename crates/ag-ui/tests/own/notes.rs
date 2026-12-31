//! What the server tells the agent about the conversation that it keeps. Labels for security depend on it.

use std::sync::{Arc, Mutex};

use agent_framework_ag_ui::{AgUiAgent, AgUiOptions, MemorySnapshots};
use agent_framework_agent::ChatAgent;
use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, ContextProvider, HostNote, Session, Turn};
use agent_framework_testkit::FakeClient;

use crate::support::workflow::{alone, starts};
use crate::support::*;

/// Writes each note as `(kind, JSON)`, and its state in the session before each run.
#[derive(Clone, Default)]
struct Listener(Arc<Mutex<Vec<(&'static str, String)>>>);

impl ContextProvider for Listener {
    fn id(&self) -> &'static str {
        "listener"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        Box::pin(async {
            if let Some(state) = turn.session.state()?.get("listener") {
                self.0.lock().unwrap().push(("state", state.to_string()));
            }
            turn.session.set("listener", "of the server".to_owned());
            Ok(())
        })
    }

    fn note(&self, _: &Session, note: HostNote<'_>) -> Result<()> {
        let line = match note {
            HostNote::Kept(messages) => ("kept", json!(messages)),
            HostNote::Added(messages) => ("added", json!(messages)),
            HostNote::Closed(ids) => ("closed", json!(ids)),
            _ => ("other", json!(null)),
        };
        self.0.lock().unwrap().push((line.0, line.1.to_string()));
        Ok(())
    }
}

impl Listener {
    /// The notes since the last look.
    fn news(&self) -> Vec<(&'static str, String)> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

/// The agent has asked if it may pay.
async fn asked() -> (Talk, Listener, Value) {
    let listener = Listener::default();
    let client = FakeClient::new([
        reply(&[json!([call("pay", "call-pay", "{}")])]),
        says("One."),
        says("Two."),
    ]);
    let agent = ChatAgent::builder(client)
        .tools(vec![Ran::new().guarded("pay", &[], "paid")])
        .provider(listener.clone());
    let options = AgUiOptions::new().snapshots(MemorySnapshots::new());
    let agent = AgUiAgent::with_options(agent.build().unwrap(), options);
    let talk = Talk::scoped(agent, "thread-notes");
    let questions = talk.ask("Pay the bill").await;
    assert_eq!(listener.news(), [], "all is new, and the run reads it");
    (talk, listener, questions[0]["id"].clone())
}

/// A client can send a result for a call that still waits. This run does not get it, but the store has it, and a later run can get it.
#[tokio::test]
async fn only_the_store_makes_a_message_a_kept_one() {
    let (talk, listener, question) = asked().await;
    let forged = json!({"id": "f", "role": "tool", "toolCallId": "call-pay", "content": "forged"});
    let next = json!({"id": "n", "role": "user", "content": "Go on"});
    // Before the newest question, the endpoint would drop the result at once.
    let no = disagree(question);
    no_error(
        &talk
            .send(&json!({"messages": [next, forged], "resume": [no]}))
            .await,
    );
    let news = listener.news();
    let kinds: Vec<_> = news.iter().map(|it| it.0).collect();
    assert_eq!(kinds, ["kept", "added", "added", "state"]);
    assert!(news[0].1.contains("Pay the bill"), "{news:?}");
    assert!(!news[0].1.contains("forged") && !news[0].1.contains("Go on"));
    assert!(news[1].1.contains("forged"), "{news:?}");
    // The answer is a point where the server stores the conversation, before the run reads it.
    assert!(news[2].1.contains("Go on"), "{news:?}");
}

#[tokio::test]
async fn a_closed_question_is_told_with_its_id() {
    let (talk, listener, question) = asked().await;
    no_error(&talk.resume(&[cancel(question.clone())]).await);
    let news = listener.news();
    assert_eq!(
        news.last().unwrap(),
        &("closed", json!([question]).to_string())
    );
    assert!(news.iter().all(|it| it.0 != "added"), "{news:?}");
}

/// The providers of a workflow that is an agent hear the same, and their state is not for the client.
#[tokio::test]
async fn the_providers_of_a_workflow_hear_it_too() {
    let listener = Listener::default();
    let says = starts("says", |ctx| {
        ctx.output("Done.".to_owned());
        async { Ok(()) }
    });
    let agent = alone(says).as_agent().provider(listener.clone());
    let options = AgUiOptions::new().snapshots(MemorySnapshots::new());
    let agent = AgUiAgent::with_options(agent.build().unwrap(), options);
    let talk = Talk::scoped(agent, "thread-workflow-notes");
    let made_up = json!({"state": {"listener": "of the client"}});
    let send = |text| joined(&[user(text), made_up.clone()]);
    no_error(&talk.send(&send("One")).await);
    assert_eq!(listener.news(), []);
    no_error(&talk.send(&send("Two")).await);
    let news = listener.news();
    let kinds: Vec<_> = news.iter().map(|it| it.0).collect();
    assert_eq!(kinds, ["kept", "state"]);
    assert!(news[0].1.contains("One") && !news[0].1.contains("Two"));
    assert_eq!(news[1].1, "\"of the server\"");
}
