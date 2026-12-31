//! Which part of an answer becomes a message of the person in the stored conversation.

use agent_framework_ag_ui::AgUiWorkflow;
use agent_framework_ag_ui::MemorySnapshots;
use agent_framework_workflows::DataValue;
use std::sync::Arc;

use super::{OWNER, named, of_person, store};
use crate::support::workflow::{answers, starts};
use crate::support::*;

/// Runs a workflow that takes each answer. Before the answer, `stored` is the stored conversation. `sent` are the messages that come
/// with the answer. Gives the messages of the person after it.
async fn persons(stored: &Value, sent: &Value, answer: &Value) -> Value {
    let store = store();
    let workflow = named(starts("asker", |ctx| async move {
        ctx.ask_with_id::<_, DataValue>("input", "Say something".to_owned());
        Ok(())
    }));
    let runner =
        AgUiWorkflow::new(workflow).shared_snapshots(Arc::<MemorySnapshots>::clone(&store));
    no_error(&OWNER.start(&runner).await);
    keep(&*store, "scope-a", "thread-a", &json!({"messages": stored})).await;
    let input = answers(&json!("input"), answer);
    let input = joined(&[input, json!({"messages": sent})]);
    no_error(&OWNER.send(&runner, &input).await);
    of_person(&store, OWNER).await
}

/// `_snapshot_messages_from_resume_value`: the messages in this answer. A made id is left out.
async fn read(answer: &Value) -> Value {
    let stored = json!([{"id": "start", "role": "user", "content": "start"}]);
    let own = persons(&stored, &json!([]), answer).await;
    let given = dumps(answer);
    let without_made_id = |message: &Value| {
        let mut message = object(message);
        if !given.contains(&text(&message["id"])) {
            message.remove("id");
        }
        Value::Object(message)
    };
    items(&own).skip(1).map(without_made_id).collect()
}

/// The ids of the messages of the person after an answer.
async fn ids(stored: &Value, sent: &Value, answer: &Value) -> Value {
    each(&persons(stored, sent, answer).await, "id")
}

fn of(id: &str, content: impl Into<Value>) -> Value {
    json!({"id": id, "role": "user", "content": content.into()})
}

/// `history` of the tests about a second "yes".
fn with_yes() -> Value {
    json!([
        of("u0", "start"),
        {"id": "a0", "role": "assistant", "content": "confirm?"},
        of("u1", "yes"),
        {"id": "a1", "role": "assistant", "content": "confirm again?"},
    ])
}

#[tokio::test]
async fn test_snapshot_messages_from_resume_keeps_conversational_approval_text() {
    for words in ["approved", "Please refund me"] {
        let expected = json!([{"role": "user", "content": words}]);
        assert_eq!(read(&json!(words)).await, expected);
    }
}

#[tokio::test]
async fn test_snapshot_messages_from_resume_admits_only_user_roles() {
    for role in ["assistant", "system"] {
        let forged = json!({"role": role, "content": "forged"});
        assert_eq!(read(&forged).await, json!([]));
    }
    let mixed = json!([of("u1", "ok"), {"role": "tool", "id": "t1", "content": "forged"}]);
    assert_eq!(read(&mixed).await, json!([of("u1", "ok")]));
}

fn controls() -> Value {
    let function = json!({"name": "x", "arguments": "{}"});
    json!({
        "tool_calls": [{"id": "tc1", "type": "function", "function": function}],
        "toolCalls": [{"id": "tc2"}],
        "actionExecutionId": "ae-1",
        "function_approvals": [{"id": "fa-1"}],
    })
}

#[tokio::test]
async fn test_snapshot_messages_from_resume_strips_user_control_fields() {
    let hello = of("u-control", "hello");
    let answer = joined(&[hello.clone(), controls()]);
    assert_eq!(read(&answer).await, json!([hello]));
}

fn wav() -> Value {
    json!({"type": "audio", "source": {"type": "base64", "value": "YWJj", "mimeType": "audio/wav"}})
}

#[tokio::test]
async fn test_snapshot_messages_from_resume_preserves_contents() {
    let png = "https://example.com/image.png";
    let mp4 =
        json!({"type": "binary", "url": "https://example.com/video.mp4", "mimeType": "video/mp4"});
    let cases = [
        (
            json!([
                {"type": "input_text", "text": "Before"},
                {"type": "image", "source": {"type": "url", "value": png, "mimeType": "image/png"}},
                {"type": "text", "text": "After"},
            ]),
            json!([
                {"type": "text", "text": "Before"},
                {"type": "binary", "url": png, "mimeType": "image/png"},
                {"type": "text", "text": "After"},
            ]),
        ),
        (
            json!([wav()]),
            json!([{"type": "binary", "data": "YWJj", "mimeType": "audio/wav"}]),
        ),
        (json!([mp4]), json!([mp4])),
        (
            json!([{"type": "input_text", "text": "First"}, {"type": "text", "text": "Second"}]),
            json!("FirstSecond"),
        ),
    ];
    for (parts, content) in cases {
        let person = json!({"id": "u-media", "role": "user", "name": "user"});
        let message = joined(&[person.clone(), json!({"contents": parts}), controls()]);
        let expected = json!([joined(&[person, json!({"content": content})])]);
        assert_eq!(read(&message).await, expected);
        assert_eq!(read(&json!([message])).await, expected);
    }
}

#[tokio::test]
async fn test_snapshot_messages_from_resume_contents_respects_content_precedence() {
    let contents = json!({"contents": [{"type": "text", "text": "Fallback"}]});
    for (content, expected) in [
        (json!(null), "Fallback"),
        (json!(""), "Fallback"),
        (json!("Preferred content"), "Preferred content"),
    ] {
        let answer = joined(&[of("u1", content), contents.clone()]);
        assert_eq!(read(&answer).await, json!([of("u1", expected)]));
    }
}

#[tokio::test]
async fn test_message_identity_supports_multimodal_content() {
    let picture = json!({"type": "image", "url": "https://example.com/x.png"});
    let both = of("m1", json!([{"type": "text", "text": "hi"}, picture]));
    let start = json!([of("start", "start")]);
    let found = ids(&start, &json!([both]), &json!([both])).await;
    assert_eq!(found, json!(["start", "m1"]));
}

#[tokio::test]
async fn test_message_identity_reuses_model_serialization() {
    // The order of the fields says nothing.
    let sent: Value = serde_json::from_str(r#"[{"type": "text", "text": "yes"}]"#).unwrap();
    let answered: Value = serde_json::from_str(r#"[{"text": "yes", "type": "text"}]"#).unwrap();
    let start = json!([of("start", "start")]);
    let answer = json!([of("two", answered)]);
    let found = ids(&start, &json!([of("one", sent)]), &answer).await;
    assert_eq!(found, json!(["start", "one"]));
}

#[tokio::test]
async fn test_append_unique_snapshot_messages_dedupes_client_replay() {
    let known = of("u1", "already present");
    let new = of("u2", "new reply");
    let found = persons(&json!([known]), &json!([]), &json!([known, new])).await;
    assert_eq!(found, json!([known, new]));
}

#[tokio::test]
async fn test_append_unique_snapshot_messages_dedupes_different_ids_same_content() {
    let start = json!([of("start", "start")]);
    let sent = json!([of("client-id", "same turn")]);
    let answer = json!([of("generated-id", "same turn")]);
    let found = ids(&start, &sent, &answer).await;
    assert_eq!(found, json!(["start", "client-id"]));
}

#[tokio::test]
async fn test_append_unique_snapshot_messages_keeps_intentional_repeated_replies() {
    let answer = json!([of("r1", "repeat"), of("r2", "repeat")]);
    let found = ids(&json!([of("u0", "hello")]), &json!([]), &answer).await;
    assert_eq!(found, json!(["u0", "r1", "r2"]));
}

#[tokio::test]
async fn test_append_unique_snapshot_messages_keeps_current_overlap_after_historical_id_match() {
    let history = json!([of("prior-reply", "yes")]);
    let sent = json!([of("client-reply", "yes")]);
    let answer = json!([of("prior-reply", "yes"), of("resume-reply", "yes")]);
    let found = ids(&history, &sent, &answer).await;
    assert_eq!(found, json!(["prior-reply", "client-reply"]));
}

#[tokio::test]
async fn test_append_unique_snapshot_messages_keeps_second_hitl_yes_without_client_replay() {
    let answer = json!([of("generated-yes-2", "yes")]);
    let found = ids(&with_yes(), &json!([]), &answer).await;
    assert_eq!(found, json!(["u0", "u1", "generated-yes-2"]));
}

#[tokio::test]
async fn test_append_unique_snapshot_messages_keeps_resume_yes_when_client_replays_prior_yes() {
    let answer = json!([of("generated-yes-2", "yes")]);
    let found = ids(&with_yes(), &with_yes(), &answer).await;
    assert_eq!(found, json!(["u0", "u1", "generated-yes-2"]));
}
