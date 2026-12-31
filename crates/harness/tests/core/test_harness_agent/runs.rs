//! Complete runs: the order of the layers, and one transcript.

use std::sync::{Arc, Mutex};

use agent_framework_agent::SessionHistory;
use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::{Content, Message, Result, Role};
use agent_framework_core::{BoxFuture, CompactionStrategy, History, HistoryStore, Session};
use agent_framework_engine::enqueue_messages;
use agent_framework_testkit::{Reply, broken_pair, say, tool};
use serde_json::json;

use crate::harness::{harness, talk};
use crate::talk::{assistant, call, count};

/// A session is a value of its own. An agent does not make it.
#[test]
fn test_create_harness_agent_create_session() {
    drop(harness().build().unwrap());
    assert_ne!(Session::new().id(), "");
}

#[test]
fn test_create_harness_agent_create_session_with_id() {
    assert_eq!(Session::with_id("custom-id").id(), "custom-id");
}

#[tokio::test]
async fn test_create_harness_agent_run_returns_response() {
    let played = talk(|harness| harness).run("hello").await;
    let last = played.response().messages.last().unwrap();
    assert_eq!(last.role, Role::ASSISTANT);
}

type Order = Arc<Mutex<Vec<String>>>;

fn note(order: &Order, text: impl Into<String>) {
    order.lock().unwrap().push(text.into());
}

struct Watch(Order);

impl CompactionStrategy for Watch {
    fn name(&self) -> &'static str {
        "Watch"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        note(
            &self.0,
            format!("compaction of {}", messages.entries().len()),
        );
        Box::pin(std::future::ready(Ok(false)))
    }
}

struct Store(Order, SessionHistory);

impl HistoryStore for Store {
    fn id(&self) -> &str {
        self.1.id()
    }

    fn load<'a>(&'a self, session: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>> {
        self.1.load(session)
    }

    fn save<'a>(
        &'a self,
        session: &'a Session,
        messages: &'a [Message],
    ) -> BoxFuture<'a, Result<()>> {
        note(&self.0, format!("save {}", messages.len()));
        self.1.save(session, messages)
    }
}

/// The tool loop is the outermost layer. In it a late message goes into the request, then the compaction sees the complete
/// conversation, then the model answers, and then the history gets the messages of this call with the late one.
#[tokio::test]
async fn test_harness_chat_client_middleware_execution_order() {
    let order = Order::default();
    let (strategy, store) = (
        Watch(Arc::clone(&order)),
        Store(Arc::clone(&order), SessionHistory::new()),
    );
    let session = Session::new();
    let (own, seen) = (session.clone(), Arc::clone(&order));
    let ask = tool("ask", &[], move |_| {
        note(&seen, "tool");
        enqueue_messages(&own, "late").unwrap();
        "ok".to_owned()
    });
    let mut talk = talk(|harness| {
        let harness = harness.compact_requests(Arc::new(strategy));
        let harness = harness.history(History::new(store));
        harness.agent(|agent| agent.tools(ask))
    });
    talk.session = session;
    let seen = Arc::clone(&order);
    talk.then(Reply::decide(move |_| {
        note(&seen, "model");
        assistant(vec![call("1", "ask", json!({}))])
    }));
    let seen = Arc::clone(&order);
    talk.then(Reply::decide(move |_| {
        note(&seen, "model");
        say("done")
    }));
    talk.goes("hello").await;
    let order = order.lock().unwrap().clone();
    let expected = [
        "compaction of 1",
        "model",
        "save 2",
        "tool",
        "compaction of 4",
        "model",
        "save 3",
    ];
    assert_eq!(order, expected);
    let saved = SessionHistory::new().load(&talk.session).await.unwrap();
    let texts: Vec<_> = saved.iter().map(Message::text).collect();
    assert_eq!(texts, ["hello", "", "", "late", "done"]);
}

#[tokio::test]
async fn test_streaming_harness_tool_call_does_not_duplicate_transcript() {
    let mut second = Vec::new();
    for is_streamed in [true, false] {
        let lookup = tool("lookup", &["query"], |arguments| {
            format!("result for {}", arguments["query"].as_str().unwrap())
        });
        let talk = talk(|harness| harness.agent(|agent| agent.tools(lookup))).streamed(is_streamed);
        let ask = call("call_1", "lookup", json!({"query": "widgets"}));
        talk.then(assistant(vec![Content::text("Looking it up."), ask]))
            .says("Done.");
        talk.goes("look up widgets").await;
        assert_eq!(talk.client.calls(), 2);
        let request = talk.last_request();
        assert_eq!(broken_pair(&request), None);
        let asked = request
            .iter()
            .filter(|message| message.text() == "look up widgets");
        assert_eq!(asked.count(), 1);
        assert_eq!(count(&request, "function_call"), 1);
        assert_eq!(talk.session.service_id(), None);
        second.push(Vec::from_iter(request.iter().map(Message::text)));
    }
    assert_eq!(second[0], second[1]);
}
