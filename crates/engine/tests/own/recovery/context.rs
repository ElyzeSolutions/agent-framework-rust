//! What context providers gave a run that saves after each model call. In Python only the first model call has it.

use std::sync::Arc;

use agent_framework_core::types::{Message, Result};
use agent_framework_core::{
    BoxFuture, ContextProvider, History, SaveContext, Session, ToolCall, Turn, from_fn,
};
use agent_framework_engine::SaveGate;
use agent_framework_testkit::{
    FakeClient, Inbox, Logs, SessionLog, TestAgent, answer, describe, saved_history, say,
};

use super::{Strict, call, gives};

/// Gives each run a note.
struct Memory;

impl ContextProvider for Memory {
    fn id(&self) -> &'static str {
        "memory"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        turn.add_messages("memory", vec![Message::user("a note")]);
        Box::pin(std::future::ready(Ok(())))
    }
}

fn model() -> FakeClient {
    FakeClient::new([
        answer(vec![call("1", "lookup")]),
        answer(vec![call("2", "lookup")]),
        say("done"),
    ])
}

const LAST_REQUEST: [&str; 8] = [
    "user:text:go",
    "assistant:text:earlier",
    "user:text:a note",
    "user:text:go",
    "assistant:function_call:1",
    "tool:function_result:1",
    "assistant:function_call:2",
    "tool:function_result:2",
];

/// The person says the same words again, so the place of the run in the history is its last one.
fn earlier(session: &Session) {
    let messages = [Message::user("go"), Message::assistant("earlier")];
    let log = serde_json::json!({ "messages": messages });
    session.set(agent_framework_core::keys::HISTORY, log);
}

#[tokio::test]
async fn each_model_call_has_the_context_in_its_first_place() {
    for is_held in [false, true] {
        for is_streamed in [false, true] {
            let client = model();
            let mut agent = TestAgent::with_history(&client, &[gives("lookup", "found")])
                .provider(Memory)
                .provider(Strict)
                .each_call();
            let gate = SaveGate::new();
            let held = is_held.then(|| gate.hold().unwrap());
            agent.gate = Some(gate);
            let session = Session::new();
            earlier(&session);
            agent.run(&session, ["go"], is_streamed).await.end.unwrap();
            let requests = client.requests();
            for (request, length) in requests.iter().zip([4, 6, 8]) {
                let sent = describe(request.messages.visible());
                assert_eq!(sent, LAST_REQUEST[..length]);
            }
            if let Some(mut held) = held {
                held.release().await.unwrap();
            }
            let saved = describe(&saved_history(&session));
            assert!(!saved.contains(&"user:text:a note".to_owned()));
            assert_eq!(saved.len(), 8);
        }
    }
}

/// A history that saves the context gives it back itself.
#[tokio::test]
async fn a_saved_context_is_not_sent_or_saved_two_times() {
    let client = model();
    let mut history = History::new(SessionLog);
    history.save_context = SaveContext::All;
    let agent = TestAgent::new(&client, &[gives("lookup", "found")])
        .provider(history)
        .provider(Memory)
        .provider(Strict)
        .each_call();
    let session = Session::new();
    agent.run(&session, ["go"], false).await.end.unwrap();
    let sent = describe(client.requests()[2].messages.visible());
    assert_eq!(sent, LAST_REQUEST[2..]);
    assert_eq!(describe(&saved_history(&session))[..6], LAST_REQUEST[2..]);
}

/// The person said the words of the note in an earlier turn, and says them again while the run works. That is another message.
#[tokio::test]
async fn an_equal_message_of_the_person_does_not_take_the_place_of_the_context() {
    let client = model();
    let mut agent = TestAgent::with_history(&client, &[gives("lookup", "found")])
        .provider(Memory)
        .provider(Strict)
        .each_call();
    let inbox = Inbox::new();
    agent.late_messages = Some(Arc::new(inbox.clone()));
    let session = Session::new();
    let messages = [Message::user("a note"), Message::assistant("earlier")];
    let log = serde_json::json!({ "messages": messages });
    session.set(agent_framework_core::keys::HISTORY, log);
    let agent = agent.tool(from_fn(move |call: &mut ToolCall, next| {
        if call.context.call_id == "1" {
            inbox.put("a", Message::user("a note"));
            inbox.put("b", Message::user("go"));
        }
        Box::pin(async move { next.run(call).await })
    }));
    agent.run(&session, ["go"], false).await.end.unwrap();
    let last = client.requests().pop().unwrap();
    let expected = [
        "user:text:a note",
        "assistant:text:earlier",
        "user:text:a note",
        "user:text:go",
        "assistant:function_call:1",
        "tool:function_result:1",
        "user:text:a note",
        "user:text:go",
        "assistant:function_call:2",
        "tool:function_result:2",
    ];
    assert_eq!(describe(last.messages.visible()), expected);
}

/// A failed run left results of a call that the history has. The context must not go between the call and its result.
#[tokio::test]
async fn the_context_does_not_split_a_call_of_an_earlier_run() {
    let client = model();
    let agent = TestAgent::with_history(&client, &[gives("lookup", "found")])
        .provider(Strict)
        .each_call();
    let ends = from_fn(|call: &mut ToolCall, _| {
        call.output = Some(vec!["found".into()]);
        Box::pin(std::future::ready(Err(
            agent_framework_core::ToolError::EndRun(None),
        )))
    });
    let session = Session::new();
    // The history has the call of this run, and only the record has its result.
    agent
        .clone()
        .tool(ends)
        .run(&session, ["go"], false)
        .await
        .end
        .unwrap();
    assert_eq!(saved_history(&session).len(), 2);

    agent
        .provider(Memory)
        .run(&session, ["next"], false)
        .await
        .end
        .unwrap();
    let last = client.requests().pop().unwrap();
    let sent = describe(last.messages.visible());
    let note = sent
        .iter()
        .position(|part| part == "user:text:a note")
        .unwrap();
    assert_eq!(sent[note + 1], "user:text:next", "{sent:?}");
}

/// The setting never fails silently. Python says nothing here.
#[tokio::test]
async fn an_agent_without_a_history_warns() {
    let logs = Logs::start();
    let client = model();
    let agent = TestAgent::new(&client, &[gives("lookup", "found")]).each_call();
    agent.run(&Session::new(), ["go"], false).await.end.unwrap();
    let warnings = logs.warnings();
    assert_eq!(warnings.len(), 1, "one for the run: {warnings:?}");
    assert!(warnings[0].contains("Chat history will not be persisted"));
    // Without a history nothing changes the requests.
    assert_eq!(client.requests()[2].messages.visible().count(), 5);
}
