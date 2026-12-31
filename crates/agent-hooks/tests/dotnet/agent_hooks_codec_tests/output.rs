//! `output`: the answer of the agent.

use agent_framework_core::AgentExt;
use agent_framework_core::types::{ChatResponse, Content, Message, Role};
use agent_framework_testkit::{FakeClient, say};
use serde_json::{Value, json};

use super::{NO_OBJECT, brief, image, image_wire, message};
use crate::guards::change;
use crate::runs::{agent, hooks, play};

/// The answer of a run after a hook wrote a part of it.
async fn after(
    messages: Vec<Message>,
    path: &'static str,
    value: Value,
) -> Result<Vec<Message>, String> {
    let client = FakeClient::new([ChatResponse::new(messages)]);
    let agent = agent(&client, hooks(change("output", path, value)));
    let end = play(agent.run("hi"), false).await.end;
    let answer = end.map_err(|error| error.message().to_owned())?;
    Ok(answer.messages)
}

fn said(id: &str, text: &str) -> Message {
    message(Role::ASSISTANT, id, vec![text.into()])
}

#[tokio::test]
async fn output_codec_replaces_single_message_text_in_place() {
    let old = vec![said("answer-1", "draft")];
    let new = after(old, "$target.content", json!("final")).await.unwrap();
    assert_eq!(brief(&new), json!([["assistant", "answer-1", "final"]]));
}

/// Nobody can say which of the messages the new text belongs to.
#[tokio::test]
async fn output_codec_replaces_multiple_messages_with_assistant_text() {
    let old = vec![said("a", "first"), said("b", "second")];
    let new = after(old, "$target.content", json!("first and second"));
    let expected = json!([["assistant", null, "first and second"]]);
    assert_eq!(brief(&new.await.unwrap()), expected);
}

/// In .NET a missing target changes nothing. In the contract a change always has a value, so there is only the null.
#[tokio::test]
async fn output_codec_distinguishes_missing_output_from_null_content() {
    let old = vec![said("a", "draft")];
    let new = after(old.clone(), "$target.content", json!(null)).await;
    assert_eq!(new, Ok(Vec::new()));
    let same = after(old, "$target.content", json!("draft")).await.unwrap();
    assert_eq!(brief(&same), json!([["assistant", "a", "draft"]]));
}

#[tokio::test]
async fn output_codec_reconciles_structured_messages_without_losing_their_identity() {
    let old = vec![
        said("title", "Draft title"),
        said("paragraph", "Draft paragraph"),
    ];
    let new = json!([
        {"role": "assistant", "content": "Final title"},
        {"role": "assistant", "content": "Draft paragraph"},
        {"role": "assistant", "content": "Conclusion"},
    ]);
    let new = after(old, "$target.content", new).await.unwrap();
    let expected = json!([
        ["assistant", "title", "Final title"],
        ["assistant", "paragraph", "Draft paragraph"],
        ["assistant", null, "Conclusion"],
    ]);
    assert_eq!(brief(&new), expected);
}

#[tokio::test]
async fn output_codec_unsupported_transform_fails_closed() {
    let cases = [
        ("$target", NO_OBJECT),
        ("$target.content", "output transform"),
    ];
    for (path, expected) in cases {
        let error = after(vec![said("a", "answer")], path, json!(42)).await;
        let error = error.unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
}

/// The contents that a hook can write into a message of the answer.
async fn contents(content: Value) -> Result<Vec<Content>, String> {
    let new = json!([{"role": "assistant", "content": content}]);
    let mut new = after(say("answer").messages, "$target.content", new).await?;
    Ok(new.remove(0).contents)
}

#[tokio::test]
async fn wire_to_contents_preserves_attachment_in_single_and_mixed_content() {
    assert_eq!(contents(image_wire()).await, Ok(vec![image()]));
    let both = json!(["Floor plan", image_wire()]);
    let expected = vec![Content::text("Floor plan"), image()];
    assert_eq!(contents(both).await, Ok(expected));
}

#[tokio::test]
async fn wire_to_contents_decodes_rich_content_and_fails_closed_on_garbage() {
    let plain = contents(json!("plain")).await;
    assert_eq!(plain, Ok(vec![Content::text("plain")]));
    let text = Value::Object(Content::text("t").to_json());
    let both = contents(json!([text, image_wire()])).await;
    assert_eq!(both, Ok(vec![Content::text("t"), image()]));
    let error = contents(json!([{"no_type": "x"}])).await.unwrap_err();
    assert!(error.contains("unsupported content item"), "{error}");
}

/// The error does not repeat what the hook wrote: that can be a text of the conversation.
#[tokio::test]
async fn wire_to_contents_reports_unknown_rich_content_type() {
    let broken = json!({"type": "function_call", "call_id": 5, "name": "private text"});
    let error = contents(broken).await.unwrap_err();
    assert!(error.contains("output"), "{error}");
    assert!(error.contains("undecodable content item"), "{error}");
    assert!(!error.contains("private"), "{error}");
}
