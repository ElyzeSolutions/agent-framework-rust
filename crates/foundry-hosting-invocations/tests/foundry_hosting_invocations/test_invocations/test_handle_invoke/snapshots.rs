//! An agent can send a text again as a whole. The caller gets each letter one time.

use agent_framework_core::types::{AgentResponseUpdate, Content, MergeMode, Role, UsageContent};
use serde_json::json;

use super::super::{host, streaming};
use crate::support::sessions::Sessions;
use crate::support::{Caller, Event, Reply, delta, done};

fn whole(text: &str) -> Content {
    Content::text(text).with_merge_mode(MergeMode::Replace)
}

fn refusal(content: Content) -> Content {
    content.with_property("core", json!({"model_output_kind": "refusal"}))
}

fn update(contents: impl Into<Vec<Content>>) -> AgentResponseUpdate {
    AgentResponseUpdate::new(contents.into())
}

fn whole_update(contents: impl Into<Vec<Content>>) -> AgentResponseUpdate {
    let mut update = update(contents);
    update.merge_mode = Some(MergeMode::Replace);
    update
}

fn of_message(id: &str, content: Content) -> AgentResponseUpdate {
    let mut update = update([content]);
    update.message_id = Some(id.to_owned());
    update
}

async fn play(updates: Vec<AgentResponseUpdate>) -> Reply {
    let caller = Caller::local(host(&streaming(updates), &Sessions::default()));
    caller.with_session("sess-1").say("Hi", true).await
}

async fn check(updates: Vec<AgentResponseUpdate>, texts: &[&str]) {
    let deltas = texts.iter().map(|text| delta(text));
    let expected: Vec<Event> = deltas.chain([done("sess-1")]).collect();
    assert_eq!(play(updates).await.events(), expected);
}

async fn check_broken(updates: Vec<AgentResponseUpdate>, text: &str) {
    let reply = play(updates).await;
    reply.assert_broken();
    assert_eq!(reply.events().len(), 2);
    assert_eq!(reply.deltas(), [text]);
}

#[tokio::test]
async fn test_streaming_text_snapshots_emit_only_missing_receipt_text() {
    let part = |text: &str| Content::text(text);
    let cases: [(Vec<Content>, &[&str]); 4] = [
        (
            vec![part("{\"sum\":"), part("43}"), whole("{\"sum\":43}")],
            &["{\"sum\":", "43}"],
        ),
        (
            vec![part("{\"sum\":"), whole("{\"sum\":43}")],
            &["{\"sum\":", "43}"],
        ),
        (vec![whole("{\"sum\":43}")], &["{\"sum\":43}"]),
        (
            vec![
                whole("{\"sum\":"),
                whole("{\"sum\":43"),
                part("}"),
                whole("{\"sum\":43}"),
            ],
            &["{\"sum\":", "43", "}"],
        ),
    ];
    for (parts, texts) in cases {
        let updates = parts.into_iter().map(|part| of_message("answer", part));
        check(updates.collect(), texts).await;
        assert_eq!(texts.concat(), "{\"sum\":43}");
    }
}

#[tokio::test]
async fn test_streaming_divergent_or_shrinking_snapshot_fails() {
    for text in ["Goodbye", "Hello", ""] {
        let updates = vec![
            update([Content::text("Hello world")]),
            update([whole(text)]),
        ];
        check_broken(updates, "Hello world").await;
    }
}

#[tokio::test]
async fn test_streaming_independent_text_runs_keep_identical_answers() {
    for is_new_message in [false, true] {
        let mut updates = vec![
            of_message("answer", Content::text("Hello")),
            of_message("answer", whole("Hello")),
        ];
        let next = if is_new_message {
            "next-answer"
        } else {
            updates.push(of_message(
                "answer",
                Content::function_call("call-1", "lookup", "{}"),
            ));
            "answer"
        };
        updates.extend([
            of_message(next, whole("Hello")),
            of_message(next, whole("Hello")),
        ]);
        check(updates, &["Hello", "Hello"]).await;
    }
}

#[tokio::test]
async fn test_streaming_late_message_metadata_does_not_repeat_existing_text() {
    let mut named = update([whole("Hello")]);
    named.author_name = Some("answer".to_owned());
    for late in [of_message("answer", whole("Hello")), named] {
        check(vec![update([Content::text("Hello")]), late], &["Hello"]).await;
    }
}

#[tokio::test]
async fn test_streaming_resets_text_on_message_metadata_boundary() {
    for boundary in ["message_id", "author_name", "role"] {
        let mut first = of_message("answer", Content::text("Hello"));
        first.author_name = Some("A".to_owned());
        first.role = Some(Role::ASSISTANT);
        let mut next = AgentResponseUpdate {
            contents: vec![whole("Hello")],
            ..first.clone()
        };
        match boundary {
            "message_id" => next.message_id = Some("next-answer".to_owned()),
            "author_name" => next.author_name = Some("B".to_owned()),
            _ => next.role = Some(Role::USER),
        }
        let updates = vec![first, update([Content::text("!")]), next];
        check(updates, &["Hello", "!", "Hello"]).await;
    }
}

#[tokio::test]
async fn test_streaming_refusal_replacement_is_scoped_to_its_output_kind() {
    let updates = vec![
        update([Content::text("Hello")]),
        update([refusal(Content::text("I cannot"))]),
        update([refusal(whole("I cannot help"))]),
    ];
    check(updates, &["Hello", "I cannot", " help"]).await;
}

#[tokio::test]
async fn test_streaming_message_replacement_normalizes_multipart_snapshot() {
    let updates = vec![
        update([Content::text("Hello")]),
        whole_update([whole("Hello"), Content::text(" world")]),
    ];
    check(updates, &["Hello", " world"]).await;
}

#[tokio::test]
async fn test_streaming_content_replacement_normalizes_multipart_run() {
    let updates = vec![
        update([Content::text("Hello")]),
        update([Content::text(" world")]),
        update([whole("Hello"), Content::text(" world")]),
    ];
    check(updates, &["Hello", " world"]).await;
}

#[tokio::test]
async fn test_streaming_message_replacement_is_idempotent_without_content_replace() {
    let updates = vec![
        update([Content::text("Hello")]),
        whole_update([Content::text("Hello")]),
    ];
    check(updates, &["Hello"]).await;
}

#[tokio::test]
async fn test_streaming_message_replacement_rejects_empty_snapshot() {
    let updates = vec![update([Content::text("Hello")]), whole_update([])];
    check_broken(updates, "Hello").await;
}

#[tokio::test]
async fn test_streaming_empty_replacement_without_prior_text_completes() {
    check(vec![whole_update([])], &[]).await;
}

#[tokio::test]
async fn test_streaming_mixed_output_message_replacement_is_idempotent() {
    let updates = vec![
        update([Content::text("Hello")]),
        update([refusal(Content::text("I cannot"))]),
        whole_update([whole("Hello"), refusal(whole("I cannot"))]),
    ];
    check(updates, &["Hello", "I cannot"]).await;
}

#[tokio::test]
async fn test_streaming_usage_does_not_split_text_snapshot() {
    let usage = || Content::from(UsageContent::default());
    let updates = vec![
        update([Content::text("Hello "), usage(), Content::text("world")]),
        update([usage()]),
        update([whole("Hello world")]),
    ];
    let reply = play(updates).await;
    assert_eq!(reply.text(), "Hello world");
}
