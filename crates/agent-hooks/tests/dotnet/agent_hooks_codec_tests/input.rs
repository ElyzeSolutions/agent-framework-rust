//! `input`: the messages of the caller.

use agent_framework_core::AgentExt;
use agent_framework_core::types::{Content, Message, Role};
use agent_framework_testkit::FakeClient;
use serde_json::{Value, json};

use super::{brief, image, image_wire, message};
use crate::guards::change;
use crate::runs::{agent, hooks, play};

/// The messages that the model got after a hook wrote a part of the input.
async fn sent(input: &[Message], path: &'static str, value: Value) -> Result<Vec<Message>, String> {
    let client = FakeClient::default();
    let agent = agent(&client, hooks(change("input", path, value)));
    let end = play(agent.run(input.to_vec()), false).await.end;
    if let Err(error) = end {
        assert_eq!(client.calls(), 0);
        return Err(error.message().to_owned());
    }
    let requests = client.requests();
    Ok(requests[0].messages.visible().cloned().collect())
}

fn user(id: &str, text: &str) -> Message {
    message(Role::USER, id, vec![text.into()])
}

#[tokio::test]
async fn input_codec_replaces_role_changed_message_and_preserves_unchanged_message() {
    let input = [
        user("opening", "Opening"),
        user("detail", "Unneeded detail"),
        user("question", "Question"),
    ];
    let new = json!([
        {"role": "system", "content": "Opening"},
        {"role": "user", "content": "Question"},
    ]);
    let sent = sent(&input, "$target.content", new).await.unwrap();
    let expected = json!([
        ["system", null, "Opening"],
        ["user", "question", "Question"]
    ]);
    assert_eq!(brief(&sent), expected);
}

#[tokio::test]
async fn input_codec_rebuilds_message_lists_without_shifting_originals() {
    let input = [
        message(Role::SYSTEM, "rule", vec!["Be concise".into()]),
        user("first", "First question"),
        user("second", "Second question"),
    ];
    let new = json!([
        {"role": "system", "content": "Be concise"},
        {"role": "user", "content": "Background"},
        {"role": "user", "content": "First question"},
        {"role": "user", "content": "Updated question"},
    ]);
    let sent = sent(&input, "$target.content", new).await.unwrap();
    let expected = json!([
        ["system", "rule", "Be concise"],
        ["user", null, "Background"],
        ["user", "first", "First question"],
        ["user", "second", "Updated question"],
    ]);
    assert_eq!(brief(&sent), expected);
}

#[tokio::test]
async fn input_codec_writes_back_role_only_without_replacing_rich_content() {
    let input = [message(Role::ASSISTANT, "m1", vec![image()])];
    let sent = sent(&input, "$target.role", json!("user")).await.unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].role, Role::USER);
    assert_eq!(sent[0].contents, input[0].contents);
}

#[tokio::test]
async fn input_codec_decodes_rich_content_without_treating_it_as_messages() {
    let input = [user("m1", "See attachment")];
    let cases = [
        (image_wire(), vec![image()]),
        (
            json!(["Caption", image_wire()]),
            vec![Content::text("Caption"), image()],
        ),
    ];
    for (new, expected) in cases {
        let sent = sent(&input, "$target.content", new).await.unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].message_id.as_deref(), Some("m1"));
        assert_eq!(sent[0].contents, expected);
    }
}

/// One message has a role. For several, the role of the input says nothing about one of them.
#[tokio::test]
async fn input_codec_rejects_invalid_role_without_changing_messages() {
    let one = vec![user("m1", "Question")];
    let two = vec![user("m1", "Question"), user("m2", "Follow-up")];
    for (input, role) in [(one, json!(3)), (two, json!("system"))] {
        let error = sent(&input, "$target.role", role).await.unwrap_err();
        assert!(error.contains("changed the input role"), "{error}");
    }
}

#[tokio::test]
async fn input_codec_expands_single_input_and_defaults_appended_role() {
    let input = [user("input-1", "Question")];
    let new = json!([
        {"role": "user", "content": "Question"},
        {"content": "One more detail"},
    ]);
    let sent = sent(&input, "$target.content", new).await.unwrap();
    let expected = json!([
        ["user", "input-1", "Question"],
        ["user", null, "One more detail"],
    ]);
    assert_eq!(brief(&sent), expected);
}

#[tokio::test]
async fn input_codec_rejects_incomplete_patch_without_changing_message() {
    let input = [user("m1", "Question")];
    let cases = [
        (json!(["replacement"]), "input object target"),
        (
            json!({"role": null, "content": "replacement"}),
            "changed the input role",
        ),
    ];
    for (new, expected) in cases {
        let error = sent(&input, "$target", new).await.unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
}

/// A message without a role is one of the user. So it is the old message with another text, and it keeps its id.
#[tokio::test]
async fn message_list_write_back_defaults_missing_role_to_user_matching_python() {
    let client = FakeClient::default();
    let new = json!([{"content": "rewritten"}]);
    let agent = agent(&client, hooks(change("pre_model_call", "$target", new)));
    let run = agent.run([user("m1", "original")]);
    play(run, false).await.end.unwrap();
    let requests = client.requests();
    let sent: Vec<_> = requests[0].messages.visible().cloned().collect();
    assert_eq!(brief(&sent), json!([["user", "m1", "rewritten"]]));
}
