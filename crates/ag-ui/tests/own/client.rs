//! The client and servers that do unusual things.

use agent_framework_ag_ui::{AgUiChatClient, AgUiConnection, RunCall, join_updates, read_resume};
use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Annotation, ErrorKind, JsonMap};
use agent_framework_core::{
    AgentExt as _, ChatClient as _, ChatOptions, ChatRequest, Delivery, Tool,
};
use agent_framework_testkit::{
    FakeTransport, HttpReply, check_no_local_call, in_time, results, tool,
};
use http::StatusCode;
use serde_json::{Value, json};

pub(super) fn sends(events: &[Value]) -> HttpReply {
    let lines: Vec<_> = events
        .iter()
        .map(|event| format!("data: {event}\n\n"))
        .collect();
    HttpReply::status(StatusCode::OK, lines.concat())
}

pub(super) fn call(id: &str, arguments: &str) -> [Value; 3] {
    [
        json!({"type": "TOOL_CALL_START", "toolCallId": id, "toolCallName": "note"}),
        json!({"type": "TOOL_CALL_ARGS", "toolCallId": id, "delta": arguments}),
        json!({"type": "TOOL_CALL_END", "toolCallId": id}),
    ]
}

pub(super) fn client(transport: &FakeTransport) -> AgUiChatClient {
    let client = AgUiChatClient::builder("https://example.test/run");
    client.transport(transport.clone()).build().unwrap()
}

pub(super) fn agent(transport: &FakeTransport, tool: &Tool) -> ChatAgent {
    let agent = ChatAgent::builder(client(transport)).tools(tool.clone());
    agent.build().unwrap()
}

#[tokio::test]
async fn the_path_of_the_address_stays_as_it_is() {
    for (address, path) in [
        ("https://example.test", "POST "),
        ("https://example.test/", "POST "),
        ("https://example.test/run", "POST run"),
        ("https://example.test/a/run/", "POST run"),
        ("https://example.test/run?code=a/b", "POST run?code=a/b"),
        ("https://example.test?code=1", "POST ?code=1"),
    ] {
        let transport = FakeTransport::new();
        let connection = AgUiConnection::new(address, transport.clone());
        in_time(connection.post(&RunCall::default()).finish())
            .await
            .unwrap();
        assert_eq!(transport.paths(), [path], "{address}");
    }
}

#[test]
fn a_key_in_the_address_is_not_shown() {
    let builder = AgUiChatClient::builder("https://example.test/run?code=secret-key");
    let before = format!("{builder:?}");
    let shown = format!("{before}{:?}", builder.build().unwrap());
    assert!(!shown.contains("secret-key"), "{shown}");
}

/// A proxy can end an answer in order while the server still writes.
#[tokio::test]
async fn a_call_of_a_run_without_an_end_does_not_run() {
    let note = tool("note", &["text"], |_| "noted".to_owned());
    let transport = FakeTransport::new().otherwise(sends(&call("c1", r#"{"text": "a"}"#)));
    let error = in_time(agent(&transport, &note).run("go").into_future())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ResponseInvalidated);
    assert_eq!(note.call_count(), 0);
}

/// The end of the first run does not confirm a call of the second one.
#[tokio::test]
async fn a_call_after_the_end_of_an_earlier_run_does_not_run() {
    let ended = json!({"type": "RUN_FINISHED"});
    let [start, half, _] = call("c2", r#"{"text": "#);
    let whole = call("c2", r#"{"text": "b"}"#);
    let mut two_calls = call("c1", r#"{"text": "a"}"#).to_vec();
    two_calls.extend([ended.clone(), start.clone(), half.clone()]);
    let mut failed = vec![ended.clone()];
    failed.extend(whole);
    failed.push(json!({"type": "RUN_ERROR", "message": "failed"}));
    for events in [vec![ended, start, half], two_calls, failed] {
        let note = tool("note", &["text"], |_| "noted".to_owned());
        let transport = FakeTransport::new().otherwise(sends(&events));
        for delivery in [Delivery::Whole, Delivery::Streamed] {
            let options = ChatOptions {
                tools: vec![note.clone()],
                ..ChatOptions::default()
            };
            let mut request = ChatRequest::new(Vec::new(), options);
            request.delivery = delivery;
            let answer = client(&transport).respond(request);
            in_time(check_no_local_call(answer)).await.unwrap_err();
        }
        let error = in_time(agent(&transport, &note).run("go").into_future())
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ResponseInvalidated);
        assert_eq!(note.call_count(), 0);
    }
}

/// A server can use the id of a call again. Each start is one call.
#[tokio::test]
async fn two_calls_with_one_id_run_both() {
    let note = tool("note", &["text"], |arguments| {
        arguments["text"].as_str().unwrap().to_owned()
    });
    let mut events = call("c1", r#"{"text": "first"}"#).to_vec();
    events.extend(call("c1", r#"{"text": "second"}"#));
    events.push(json!({"type": "RUN_FINISHED"}));
    let done = json!({"type": "TEXT_MESSAGE_CONTENT", "messageId": "m1", "delta": "done"});
    let transport = FakeTransport::new()
        .reply(sends(&events))
        .reply(sends(&[done]));
    let answer = in_time(agent(&transport, &note).run("go").into_future())
        .await
        .unwrap();
    assert_eq!(answer.text(), "done");
    assert_eq!(
        results(&answer.messages),
        [("c1", "first"), ("c1", "second")]
    );
}

/// Two runs in one answer can use one id for two messages.
#[tokio::test]
async fn a_note_goes_to_the_message_of_its_own_run() {
    let start = |run| json!({"type": "RUN_STARTED", "threadId": "t", "runId": run});
    let said = |text| json!({"type": "TEXT_MESSAGE_CONTENT", "messageId": "m1", "delta": text});
    let value = json!({"messageId": "m1", "annotations": [{"type": "citation"}]});
    let note = json!({"type": "CUSTOM", "name": "annotations", "value": value});
    let events = [start("r1"), said("one"), start("r2"), said("two"), note];
    let transport = FakeTransport::new().reply(sends(&events));
    let request = ChatRequest::new(Vec::new(), ChatOptions::default());
    let answer = in_time(client(&transport).respond(request).finish())
        .await
        .unwrap();
    let notes = answer
        .messages
        .iter()
        .map(|message| message.contents[0].annotations.clone());
    assert_eq!(
        notes.collect::<Vec<_>>(),
        [None, Some(vec![Annotation::citation()])]
    );
    assert!(
        answer
            .messages
            .iter()
            .all(|message| message.message_id.as_deref() == Some("m1"))
    );
}

#[test]
fn no_updates_make_an_empty_answer() {
    assert_eq!(join_updates([]).unwrap().messages, []);
}

#[test]
fn a_wrong_answer_to_a_question_is_not_repeated_in_the_error() {
    for resume in [
        json!("secret words"),
        json!({"text": "secret words"}),
        json!([{"value": "secret words"}]),
    ] {
        let error = read_resume(resume).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
        assert!(!format!("{error:?}").contains("secret"));
    }
}

#[test]
fn a_closed_question_without_an_answer_has_no_payload() {
    let closed = read_resume(json!([{"id": "q1", "status": "cancelled"}])).unwrap();
    assert_eq!(
        serde_json::to_value(closed).unwrap(),
        json!([{"interruptId": "q1", "status": "cancelled"}])
    );
    let empty = read_resume(json!([{"id": "q1"}])).unwrap();
    assert_eq!(empty[0].payload, Some(Value::Object(JsonMap::new())));
}

#[tokio::test]
async fn review_each_run_needs_its_own_end() {
    let note = tool("note", &["text"], |_| "noted".to_owned());
    let mut events = vec![
        json!({"type":"RUN_STARTED","threadId":"t","runId":"one"}),
        json!({"type":"RUN_FINISHED","threadId":"t","runId":"one"}),
        json!({"type":"RUN_STARTED","threadId":"t","runId":"two"}),
    ];
    events.extend(call("c2", r#"{"text":"unfinished"}"#));
    let transport = FakeTransport::new()
        .reply(sends(&events))
        .reply(sends(&[json!({"type":"RUN_FINISHED"})]));
    let result = in_time(agent(&transport, &note).run("go").into_future()).await;
    assert_eq!(note.call_count(), 0);
    assert_eq!(result.unwrap_err().kind(), ErrorKind::ResponseInvalidated);
}

/// Many events, or one that never ends.
#[tokio::test]
async fn an_answer_has_a_longest_length() {
    let text = json!({"type": "TEXT_MESSAGE_CONTENT", "messageId": "m", "delta": "a".repeat(300)});
    let endless = HttpReply::status(StatusCode::OK, format!("data: {}", "a".repeat(2_000)));
    let many = vec![text; 5];
    for (reply, limit, is_good) in [
        (sends(&many), 1_000, false),
        (endless, 1_000, false),
        (sends(&many), 5_000, true),
    ] {
        let transport = FakeTransport::new().otherwise(reply);
        let client = AgUiChatClient::builder("https://example.test/run").max_answer(limit);
        let client = client.transport(transport).build().unwrap();
        let request = ChatRequest::new(vec!["go".into()], ChatOptions::default());
        let answer = in_time(client.respond(request).finish()).await;
        assert_eq!(answer.is_ok(), is_good);
        if let Err(error) = answer {
            assert_eq!(error.kind(), ErrorKind::ChatClientInvalidResponse);
        }
    }
}
