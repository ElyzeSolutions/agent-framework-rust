//! The caller sends the same request again after an error. The model sees each message one time, in the right order.

use agent_framework_core::types::{Content, ErrorKind, Message, Result, Role};
use agent_framework_core::{BoxFuture, ContextProvider, Session, Turn, keys};
use agent_framework_engine::RunInput;
use agent_framework_testkit::{
    FakeClient, Fault, Requests, StrictPairs, TestAgent, describe, reloaded, saved_history, say,
};
use serde_json::{Value, json};

use super::{assert_failed, calls, gives, lookup};

const EXCHANGE: [&str; 3] = [
    "user:text:go",
    "assistant:function_call:c1",
    "tool:function_result:c1",
];

fn seen(requests: &Requests, place: usize) -> Vec<String> {
    describe(requests.all()[place].messages.visible())
}

#[tokio::test]
async fn test_two_failed_runs_keep_the_conversation_in_order() {
    for is_streamed in [false, true] {
        let client = FakeClient::new([calls("c1", "book"), calls("c2", "book"), say("final")]);
        let requests = Requests::new();
        let agent = TestAgent::with_history(&client, &[gives("book", "booked")])
            .chat(requests.clone())
            .chat(Fault::at([2, 4]));
        let session = Session::new();
        for text in ["U1", "U2"] {
            let failed = agent.run(&session, [text], is_streamed).await;
            assert_failed(&failed, "model down");
        }
        requests.clear();
        agent.run(&session, ["U3"], is_streamed).await.end.unwrap();
        let expected = [
            "user:text:U1",
            "assistant:function_call:c1",
            "tool:function_result:c1",
            "user:text:U2",
            "assistant:function_call:c2",
            "tool:function_result:c2",
            "user:text:U3",
        ];
        assert_eq!(seen(&requests, 0), expected);
    }
}

#[tokio::test]
async fn test_retry_does_not_send_the_failed_input_twice() {
    let inputs: [(&[&str], &[&str]); 3] = [
        (&["go"], &[]),
        (&["never mind"], &["user:text:never mind"]),
        (&["go", "go"], &["user:text:go"]),
    ];
    for is_streamed in [false, true] {
        for is_reloaded in [false, true] {
            for (input, new) in inputs {
                let client = FakeClient::new([calls("c1", "lookup"), say("done")]);
                let lookup = lookup();
                let requests = Requests::new();
                let agent = TestAgent::with_history(&client, std::slice::from_ref(&lookup))
                    .chat(Fault::at([2]))
                    .chat(requests.clone())
                    .chat(StrictPairs);
                let mut session = Session::new();
                let failed = agent.run(&session, ["go"], is_streamed).await;
                assert_failed(&failed, "model down");
                if is_reloaded {
                    session = reloaded(&session);
                }
                let input = input.iter().copied();
                let played = agent.run(&session, input, is_streamed).await;
                assert_eq!(played.response().text(), "done");
                assert_eq!(lookup.call_count(), 1);
                let mut expected = EXCHANGE.to_vec();
                expected.extend(new);
                assert_eq!(describe(requests.last().messages.visible()), expected);
                expected.push("assistant:text:done");
                assert_eq!(describe(&saved_history(&session)), expected);
            }
        }
    }
}

/// Writes the input again without private words.
struct Redact;

impl ContextProvider for Redact {
    fn id(&self) -> &'static str {
        "redact"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        for message in &mut turn.input {
            *message = Message::user(message.text().replace("private", "redacted"));
        }
        Box::pin(std::future::ready(Ok(())))
    }
}

#[tokio::test]
async fn test_recovery_preserves_provider_replaced_input() {
    for is_streamed in [false, true] {
        for saves_each_call in [false, true] {
            let client = FakeClient::new([calls("c1", "lookup"), say("done")]);
            let requests = Requests::new();
            let mut agent = TestAgent::with_history(&client, &[lookup()])
                .provider(Redact)
                .chat(Fault::at([2]))
                .chat(requests.clone());
            agent.saves_each_call = saves_each_call;
            let session = Session::new();
            let failed = agent.run(&session, ["private first"], is_streamed).await;
            assert_failed(&failed, "model down");
            let input = ["private first", "private next"];
            agent.run(&session, input, is_streamed).await.end.unwrap();
            let expected = [
                "user:text:redacted first",
                "assistant:function_call:c1",
                "tool:function_result:c1",
                "user:text:redacted next",
            ];
            assert_eq!(describe(requests.last().messages.visible()), expected);
        }
    }
}

#[tokio::test]
async fn test_a_repeat_of_an_older_runs_message_is_new_input() {
    for is_streamed in [false, true] {
        let client = FakeClient::new([calls("c1", "book"), calls("c2", "book"), say("done")]);
        let requests = Requests::new();
        let agent = TestAgent::with_history(&client, &[gives("book", "booked")])
            .chat(requests.clone())
            .chat(Fault::at([2, 4]))
            .chat(StrictPairs);
        let session = Session::new();
        for text in ["yes", "no"] {
            let failed = agent.run(&session, [text], is_streamed).await;
            assert_failed(&failed, "model down");
        }
        requests.clear();
        agent.run(&session, ["yes"], is_streamed).await.end.unwrap();
        let mut expected = vec![
            "user:text:yes",
            "assistant:function_call:c1",
            "tool:function_result:c1",
            "user:text:no",
            "assistant:function_call:c2",
            "tool:function_result:c2",
            "user:text:yes",
        ];
        assert_eq!(seen(&requests, 0), expected);
        expected.push("assistant:text:done");
        assert_eq!(describe(&saved_history(&session)), expected);
    }
}

#[tokio::test]
async fn test_retry_chain_does_not_repeat_the_original_request() {
    for is_streamed in [false, true] {
        let client = FakeClient::new([calls("c1", "lookup"), calls("c2", "lookup"), say("done")]);
        let lookup = lookup();
        let requests = Requests::new();
        let agent = TestAgent::with_history(&client, std::slice::from_ref(&lookup))
            .chat(requests.clone())
            .chat(Fault::at([2, 4]))
            .chat(StrictPairs);
        let session = Session::new();
        let inputs: [&[&str]; 2] = [&["go"], &["go", "extra"]];
        for input in inputs {
            let input = input.iter().copied();
            let failed = agent.run(&session, input, is_streamed).await;
            assert_failed(&failed, "model down");
        }
        requests.clear();
        let last = agent.run(&session, ["go", "extra"], is_streamed).await;
        last.end.unwrap();
        let mut expected = EXCHANGE.to_vec();
        expected.extend([
            "user:text:extra",
            "assistant:function_call:c2",
            "tool:function_result:c2",
        ]);
        assert_eq!(seen(&requests, 0), expected);
        expected.push("assistant:text:done");
        assert_eq!(describe(&saved_history(&session)), expected);
        assert_eq!(lookup.call_count(), 2);
    }
}

#[tokio::test]
async fn test_retry_that_recorded_nothing_keeps_its_new_text() {
    for is_streamed in [false, true] {
        let client = FakeClient::new([calls("c1", "lookup"), say("done")]);
        let lookup = lookup();
        let requests = Requests::new();
        let agent = TestAgent::with_history(&client, std::slice::from_ref(&lookup))
            .chat(requests.clone())
            .chat(Fault::at([2, 3]))
            .chat(StrictPairs);
        let session = Session::new();
        let inputs: [&[&str]; 2] = [&["go"], &["go", "extra"]];
        for input in inputs {
            let input = input.iter().copied();
            let failed = agent.run(&session, input, is_streamed).await;
            assert_failed(&failed, "model down");
        }
        requests.clear();
        let last = agent.run(&session, ["go", "extra"], is_streamed).await;
        last.end.unwrap();
        let mut expected = EXCHANGE.to_vec();
        expected.push("user:text:extra");
        assert_eq!(seen(&requests, 0), expected);
        expected.push("assistant:text:done");
        assert_eq!(describe(&saved_history(&session)), expected);
        assert_eq!(lookup.call_count(), 1);
    }
}

fn attachments() -> [Content; 2] {
    let of = |kind: &str, uri: &str| {
        let json = json!({"type": kind, "uri": uri, "media_type": "image/png"});
        serde_json::from_value(json).unwrap()
    };
    [
        of("data", "data:image/png;base64,cG5n"),
        of("uri", "https://example.com/a.png"),
    ]
}

/// A session after a run that failed with this input.
async fn failed_with(input: Vec<Message>) -> Session {
    let client = FakeClient::new([calls("c1", "lookup")]);
    let agent = TestAgent::with_history(&client, &[lookup()]).chat(Fault::at([2]));
    let session = Session::new();
    let failed = agent.run(&session, input, false).await;
    assert_failed(&failed, "model down");
    session
}

#[tokio::test]
async fn test_retry_drops_only_the_content_the_failed_request_held() {
    let cases: [(Role, &str, bool, &[&str]); 4] = [
        (Role::USER, "alice", false, &[]),
        (
            Role::SYSTEM,
            "alice",
            false,
            &["system:text:go", "system:data", "system:uri"],
        ),
        (
            Role::USER,
            "bob",
            false,
            &["user:text:go", "user:data", "user:uri"],
        ),
        (Role::USER, "alice", true, &["user:data"]),
    ];
    for (role, author, has_extra, kept) in cases {
        let message = |role: Role, author: &str| {
            let mut contents = vec![Content::text("go")];
            contents.extend(attachments());
            Message::new(role, contents).with_author(author)
        };
        let session = failed_with(vec![message(Role::USER, "alice")]).await;
        let mut retry = message(role, author);
        if has_extra {
            retry.contents.extend(attachments().into_iter().take(1));
        }
        let start = RunInput::read(&session, vec![retry]).unwrap();
        assert_eq!(describe(&start.new), kept);
    }
}

#[tokio::test]
async fn test_retry_drops_a_replayed_call_together_with_its_recorded_result() {
    let session = failed_with(vec![Message::user("go")]).await;
    let replay = vec![
        Message::user("go"),
        Message::new(Role::ASSISTANT, vec![super::call("c1", "halt")]),
        Message::tool(vec![Content::function_result("c1", "stopped")]),
        Message::user("next"),
    ];
    let start = RunInput::read(&session, replay).unwrap();
    assert_eq!(describe(&start.new), ["user:text:next"]);
}

#[tokio::test]
async fn test_invalid_settlement_record_is_rejected() {
    let records = [
        json!({"runs": "go"}),
        json!({"runs": []}),
        json!({"runs": ["go"]}),
        json!({"runs": [{"input_messages": "go", "messages": [], "request_keys": []}]}),
        json!({"runs": [{"input_messages": [], "messages": [], "request_keys": [1]}]}),
        json!({"runs": [{"input_messages": [], "messages": []}]}),
        json!({"runs": [{"input_messages": ["go"], "messages": [], "request_keys": []}]}),
    ];
    for record in records {
        let session = Session::new();
        session.set(keys::SETTLEMENT, record.clone());
        let error = RunInput::read(&session, Vec::new()).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Storage);
        let text = error.to_string();
        assert!(
            text.contains("pending function-settlement record"),
            "{text}"
        );
        // The record stays as it is, and the model hears nothing.
        assert_eq!(
            session.get::<Value>(keys::SETTLEMENT).unwrap(),
            Some(record)
        );
        let client = FakeClient::default();
        let agent = TestAgent::with_history(&client, &[]);
        let played = agent.run(&session, ["go"], false).await;
        assert!(played.end.is_err());
        assert_eq!(client.calls(), 0);
    }
}
