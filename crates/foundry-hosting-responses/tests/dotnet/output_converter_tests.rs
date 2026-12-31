//! `OutputConverterTests.cs`: what an agent says as events of an answer.

use agent_framework_core::types::{AgentResponseUpdate, Annotation, Content};
use agent_framework_testkit::{Act, agent_update};
use serde_json::{Value, json};

use crate::support::cites::{annotation, cited};
use crate::support::{Caller, Reply, agent, call, content, host, text};

/// The answer of an agent that gives these updates.
async fn answer(updates: Vec<AgentResponseUpdate>) -> Reply {
    let host = host(&agent(Act::Stream(updates)));
    let reply = Caller::local(host).say("hi", true).await;
    reply.complete();
    reply
}

fn part_of(id: &str, content: Content) -> AgentResponseUpdate {
    agent_update(Some(id), vec![content])
}

/// One content alone gives an answer without an item.
async fn assert_has_no_item(content: Content) {
    let reply = answer(vec![agent_update(None, vec![content])]).await;
    assert_eq!(reply.output(), [] as [Value; 0]);
    assert_eq!(reply.events_of("response.output_item.added").len(), 0);
}

fn image() -> Content {
    content(json!({"type": "data", "uri": "data:image/png;base64,aWNv", "media_type": "image/png"}))
}

#[tokio::test]
async fn convert_updates_to_events_async_empty_text_content_no_text_delta_emitted_async() {
    let reply = answer(vec![part_of("msg_1", text(""))]).await;
    assert_eq!(reply.events_of("response.output_text.delta").len(), 0);
}

#[tokio::test]
async fn convert_updates_to_events_async_different_message_ids_creates_multiple_messages_async() {
    let reply = answer(vec![
        part_of("msg_1", text("First")),
        part_of("msg_2", text("Second")),
    ])
    .await;
    assert_eq!(reply.events_of("response.output_item.added").len(), 2);
    let texts: Vec<_> = reply
        .output()
        .iter()
        .map(|item| item["content"][0]["text"].clone())
        .collect();
    assert_eq!(texts, ["First", "Second"]);
}

#[tokio::test]
async fn convert_updates_to_events_async_null_message_ids_treated_as_same_message_async() {
    let update = |text: &str| agent_update(None, vec![Content::text(text)]);
    let reply = answer(vec![update("First"), update("Second")]).await;
    assert_eq!(reply.events_of("response.output_item.added").len(), 1);
    assert_eq!(reply.text(), "FirstSecond");
}

#[tokio::test]
async fn convert_updates_to_events_async_data_content_is_skipped_with_no_events_async() {
    assert_has_no_item(image()).await;
}

#[tokio::test]
async fn convert_updates_to_events_async_uri_content_is_skipped_with_no_events_async() {
    let file = json!({
        "type": "uri", "uri": "https://example.com/file.txt", "media_type": "text/plain",
    });
    assert_has_no_item(content(file)).await;
}

/// The answer of a person only comes in. It never goes out again.
#[tokio::test]
async fn convert_updates_to_events_async_tool_approval_response_not_re_emitted_async() {
    let decision = json!({
        "type": "function_approval_response", "id": "af_x", "approved": true,
        "function_call": call("call_1", "noop", json!({})),
    });
    assert_has_no_item(content(decision)).await;
}

/// The citations in the answer, which are also the ones in the events.
fn cites(reply: &Reply) -> Vec<Value> {
    let events = reply.events_of("response.output_text.annotation.added");
    let events = events.into_iter();
    let shown: Vec<Value> = events.map(|event| event["annotation"].clone()).collect();
    let parts = reply.parts();
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0]["annotations"], json!(shown));
    shown
}

/// An update that only adds citations to a message.
fn notes(notes: Vec<Annotation>) -> AgentResponseUpdate {
    part_of("msg_1", cited("", notes))
}

fn page() -> Annotation {
    annotation(json!({
        "type": "citation", "url": "https://example.com/doc", "title": "Example Document",
        "annotated_regions": [{"type": "text_span", "start_index": 0, "end_index": 5}],
    }))
}

#[tokio::test]
async fn convert_updates_to_events_async_duplicate_citation_across_content_updates_emits_once_async()
 {
    let first = part_of("msg_1", cited("Hello", vec![page()]));
    let reply = answer(vec![first, notes(vec![page()])]).await;
    let page = json!({
        "type": "url_citation", "url": "https://example.com/doc", "title": "Example Document",
        "start_index": 0, "end_index": 5,
    });
    assert_eq!(cites(&reply), [page]);
}

/// A file with its name, or only its path.
fn file(id: &str, name: Option<&str>, index: u32) -> Annotation {
    annotation(json!({
        "type": "citation", "file_id": id, "url": name, "additional_properties": {"index": index},
    }))
}

type Place<'a> = (&'a str, &'a str, u32, u32, &'a str);

fn in_container((container, id, start, end, name): Place<'_>) -> Annotation {
    annotation(json!({
        "type": "citation", "file_id": id, "url": name,
        "annotated_regions": [{"type": "text_span", "start_index": start, "end_index": end}],
        "additional_properties": {"container_id": container},
    }))
}

fn container_cite((container, id, start, end, name): Place<'_>) -> Value {
    json!({
        "type": "container_file_citation", "container_id": container, "file_id": id, "filename": name,
        "start_index": start, "end_index": end,
    })
}

const REPORT: Place<'_> = ("container_123", "file_123", 4, 9, "report.pdf");

#[tokio::test]
async fn convert_updates_to_events_async_duplicate_file_annotations_emits_distinct_references_in_order_async()
 {
    let id = "file_123";
    let name = Some("report.pdf");
    let first = || vec![file(id, name, 2), in_container(REPORT), file(id, None, 3)];
    let mut again = first();
    again.extend([
        file(id, name, 7),
        file(id, None, 6),
        file("file_456", None, 3),
    ]);
    let text = part_of("msg_1", text("See the report and download it here."));
    let reply = answer(vec![text, notes(first()), notes(again)]).await;
    let cite = |index: u32| json!({"type": "file_citation", "file_id": id, "filename": "report.pdf", "index": index});
    let path = |id: &str, index: u32| json!({"type": "file_path", "file_id": id, "index": index});
    let expected = [
        cite(2),
        container_cite(REPORT),
        path(id, 3),
        cite(7),
        path(id, 6),
        path("file_456", 3),
    ];
    assert_eq!(cites(&reply), expected);
}

#[tokio::test]
async fn convert_updates_to_events_async_keeps_distinct_container_citations_async() {
    let others: [Place<'_>; 5] = [
        ("container_456", "file_123", 4, 9, "report.pdf"),
        ("container_123", "file_456", 4, 9, "report.pdf"),
        ("container_123", "file_123", 10, 15, "report.pdf"),
        ("container_123", "file_123", 4, 12, "report.pdf"),
        ("container_123", "file_123", 4, 9, "other.pdf"),
    ];
    for other in others {
        let text = part_of("msg_1", text("See the attached reports."));
        let updates = vec![
            text,
            notes(vec![in_container(REPORT)]),
            notes(vec![in_container(other)]),
        ];
        let expected = [container_cite(REPORT), container_cite(other)];
        assert_eq!(cites(&answer(updates).await), expected);
    }
}

#[tokio::test]
async fn convert_updates_to_events_async_annotation_on_data_content_is_skipped_async() {
    let mut image = image();
    image.annotations = Some(vec![page()]);
    let reply = answer(vec![
        part_of("msg_1", text("Hello")),
        part_of("msg_1", image),
    ])
    .await;
    assert_eq!(cites(&reply), [] as [Value; 0]);
}
