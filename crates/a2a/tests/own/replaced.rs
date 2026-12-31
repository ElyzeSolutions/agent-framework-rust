//! An agent that takes back a text that it gave before. Server and client work together here.

use agent_framework_a2a::protocol::{
    GetTaskRequest, StreamResponse, Task, TaskArtifactUpdateEvent,
};
use agent_framework_a2a::server::{RequestHandler as _, ServiceParams};
use agent_framework_a2a::{A2AAgent, A2AExecutor, A2AServer, ArtifactWriter};
use agent_framework_core::RunRequest;
use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Content, MergeMode};
use agent_framework_testkit::agent_update;

use crate::events::{context, events, results};
use crate::fake_agent::{FakeAgent, part};
use crate::remote::{in_time, streamed, whole};
use crate::site::Site;

fn new(text: &str) -> Content {
    Content::text(text).with_merge_mode(MergeMode::Replace)
}

fn says(contents: Vec<Content>) -> AgentResponseUpdate {
    agent_update(Some("m"), contents)
}

/// The update has the whole message.
fn all(contents: Vec<Content>) -> AgentResponseUpdate {
    AgentResponseUpdate {
        merge_mode: Some(MergeMode::Replace),
        ..says(contents)
    }
}

/// Answers that change, and the texts that a reader has at the end.
fn answers() -> Vec<(Vec<AgentResponseUpdate>, &'static str)> {
    let text = |text: &str| says(vec![Content::text(text)]);
    let file = || Content::data(b"a picture", "image/png");
    let look = || Content::function_call("call-1", "look", "{}");
    vec![
        (vec![text("Hel"), says(vec![new("Hello")])], "Hello"),
        (
            vec![text("Hel"), all(vec![Content::text("Hello")])],
            "Hello",
        ),
        (
            vec![text("Hel"), says(vec![new("Hello")]), text(" you")],
            "Hello you",
        ),
        // Only the texts next to it go away.
        (
            vec![
                says(vec![Content::text("Look: "), file()]),
                text("a cat"),
                says(vec![new("a dog")]),
            ],
            "Look: a dog",
        ),
        (
            vec![
                text("I look. "),
                says(vec![look()]),
                text("A cat"),
                says(vec![new("A dog")]),
            ],
            "I look. A dog",
        ),
        (vec![text("Wrong"), says(vec![new("")])], ""),
        (vec![text("Wrong"), all(Vec::new())], ""),
        (vec![says(vec![new("Hel")]), text("lo")], "Hello"),
        // The agent names the message late.
        (vec![part(None, "Hel"), says(vec![new("Hello")])], "Hello"),
    ]
}

fn executor(updates: Vec<AgentResponseUpdate>, has_marks: bool) -> A2AExecutor {
    let executor = A2AExecutor::builder(FakeAgent::streaming(updates)).stream(true);
    let executor = executor.events(move || {
        let writer = ArtifactWriter::new();
        if has_marks {
            writer.with_last_marks()
        } else {
            writer
        }
    });
    executor.build().unwrap()
}

/// The texts beside a file have a space between them in some views.
fn letters(text: &str) -> String {
    text.split_whitespace().collect()
}

fn text_of(task: &Task) -> String {
    let artifacts = task.artifacts.iter().flatten();
    let parts = artifacts.flat_map(|artifact| &artifact.parts);
    parts.filter_map(|part| part.as_text()).collect()
}

fn files(answer: &AgentResponse) -> usize {
    let contents = answer.messages.iter().flat_map(|message| &message.contents);
    contents.filter(|it| it.type_name() == "data").count()
}

#[tokio::test]
async fn a_replaced_text_is_replaced_for_everybody() {
    for has_marks in [false, true] {
        for (updates, expected) in answers() {
            let local = AgentResponse::from_updates(updates.clone()).unwrap();
            // The table itself is right.
            let expected = letters(expected);
            assert_eq!(letters(&local.text()), expected);
            let server = A2AServer::builder(executor(updates, has_marks)).build();
            let site = Site::of(&server).await;
            let there = A2AAgent::builder().url(&site.url).build().await.unwrap();

            let (_, live) = streamed(&there, RunRequest::new("Hi")).await;
            assert_eq!(letters(&live.text()), expected, "{has_marks}");
            assert_eq!(files(&live), files(&local));

            // With marks, a text that goes away before its mark comes was never there. Then the answer names no task.
            assert!(live.response_id.is_some() || (has_marks && expected.is_empty()));
            if let Some(id) = live.response_id {
                let request = GetTaskRequest {
                    id,
                    history_length: None,
                    tenant: None,
                };
                let stored = in_time(server.get_task(&ServiceParams::new(), request)).await;
                let stored = text_of(&stored.unwrap());
                assert_eq!(letters(&stored), expected, "{has_marks}");
            }

            let answer = whole(&there, RunRequest::new("Hi")).await;
            assert_eq!(letters(&answer.text()), expected, "{has_marks}");
        }
    }
}

async fn written(
    updates: Vec<AgentResponseUpdate>,
    has_marks: bool,
) -> Vec<TaskArtifactUpdateEvent> {
    let events: Vec<StreamResponse> = events(&executor(updates, has_marks), context("Hi")).await;
    results(&events)
}

fn seen(result: &TaskArtifactUpdateEvent) -> (&str, String, bool, bool) {
    let artifact = &result.artifact;
    let texts = artifact.parts.iter().filter_map(|part| part.as_text());
    (
        &artifact.artifact_id,
        texts.collect(),
        result.append == Some(true),
        result.last_chunk == Some(true),
    )
}

/// The part that waits for its mark is a part of the text that the agent takes back, so it never goes out.
#[tokio::test]
async fn a_part_that_waits_goes_away_with_its_text() {
    let updates = vec![
        part(Some("m"), "One"),
        part(Some("m"), "Two"),
        says(vec![new("Three")]),
        part(Some("m"), "Four"),
    ];
    let results = written(updates, true).await;
    let seen: Vec<_> = results.iter().map(seen).collect();
    assert_eq!(
        seen,
        [
            ("m", "One".to_owned(), false, false),
            ("m", "Three".to_owned(), false, false),
            ("m", "Four".to_owned(), true, true),
        ]
    );
}

/// Two messages can grow at the same time. What a message had before stays, as in the whole answer.
#[tokio::test]
async fn a_message_that_goes_on_keeps_its_first_part() {
    let updates = vec![
        part(Some("m"), "One. "),
        part(Some("other"), "Beside"),
        part(Some("m"), "Tw"),
        says(vec![new("Two.")]),
    ];
    let results = written(updates, false).await;
    let last = seen(results.last().unwrap());
    assert_eq!(last, ("m", "One. Two.".to_owned(), false, false));
}

/// The properties of the artifact are not lost when it goes out again.
#[tokio::test]
async fn the_properties_stay() {
    let with = |key: &str, mut update: AgentResponseUpdate| {
        let fields = serde_json::json!({ key: true });
        update.additional_properties = serde_json::from_value(fields).unwrap();
        update
    };
    let updates = vec![
        with("first", part(Some("m"), "Hel")),
        with("second", says(vec![new("Hello")])),
    ];
    let results = written(updates, false).await;
    let metadata = results[1].artifact.metadata.as_ref().unwrap();
    assert!(metadata.contains_key("first") && metadata.contains_key("second"));
}
