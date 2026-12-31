use agent_framework_core::types::{AgentResponseUpdate, Annotation, Content, Role};
use agent_framework_testkit::{Act, ScriptedAgent, agent_update};
use serde_json::{Value, json};

use crate::server::{hosting, of};

fn source(title: &str, spans: &[(u64, u64)]) -> Annotation {
    let spans = spans
        .iter()
        .map(|(start, end)| json!({"type": "text_span", "start_index": start, "end_index": end}));
    let note = Annotation::citation().with("url", "https://example.com/source");
    let note = note.with("annotated_regions", spans.collect::<Vec<_>>());
    if title.is_empty() {
        note
    } else {
        note.with("title", title)
    }
}

fn text(text: &str, notes: Vec<Annotation>) -> Content {
    notes
        .into_iter()
        .fold(Content::text(text), Content::with_annotation)
}

async fn events_of(updates: Vec<AgentResponseUpdate>) -> Vec<Value> {
    let agent = ScriptedAgent::new(Act::Stream(updates));
    hosting(agent).stream(json!({"input": "test"})).await
}

/// The annotations of the one text.
async fn notes_of(content: Content) -> Vec<Value> {
    let events = events_of(vec![agent_update(Some("m"), vec![content])]).await;
    let done = of(&events, "response.output_text.done");
    assert_eq!(done.len(), 1);
    let part = of(&events, "response.content_part.done")[0];
    part["part"]["annotations"].as_array().unwrap().clone()
}

/// The texts of the finished messages.
fn texts(events: &[Value]) -> Vec<String> {
    let done = of(events, "response.output_item.done").into_iter();
    let text = |event: &Value| {
        event["item"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    done.map(text).collect()
}

fn update(
    id: Option<&str>,
    author: Option<&str>,
    role: Option<Role>,
    words: &str,
) -> AgentResponseUpdate {
    let mut update = agent_update(id, vec![Content::text(words)]);
    update.author_name = author.map(str::to_owned);
    update.role = role;
    update
}

#[tokio::test]
async fn to_streaming_response_separates_messages_by_author_or_role_async() {
    let first = update(
        None,
        Some("researcher"),
        Some(Role::ASSISTANT),
        "Found the listing.",
    );
    let second = update(
        None,
        Some("editor"),
        Some(Role::ASSISTANT),
        "Availability confirmed.",
    );
    let events = events_of(vec![first.clone(), second]).await;
    assert_eq!(
        texts(&events),
        ["Found the listing.", "Availability confirmed."]
    );
}

#[tokio::test]
async fn to_streaming_response_merges_sparse_message_deltas_async() {
    for has_first in [true, false] {
        let mut updates = [
            update(None, None, None, "Found"),
            update(None, None, None, " it."),
        ];
        let named = &mut updates[usize::from(!has_first)];
        *named = update(
            Some("message-1"),
            Some("researcher"),
            Some(Role::ASSISTANT),
            &{
                let words = named.contents[0].as_text().unwrap();
                words.to_owned()
            },
        );
        assert_eq!(texts(&events_of(updates.to_vec()).await), ["Found it."]);
    }
}

#[tokio::test]
async fn to_streaming_response_sparse_text_deltas_remain_in_one_message_async() {
    let named = |words: &str| update(Some("m"), Some("assistant"), Some(Role::ASSISTANT), words);
    let sparse = |words: &str| update(None, None, None, words);
    for updates in [
        vec![named("Hello"), sparse(" world."), sparse(" Bye")],
        vec![sparse("Hello"), sparse(" world."), named(" Bye")],
    ] {
        let events = events_of(updates).await;
        assert_eq!(of(&events, "response.output_item.added").len(), 1);
        assert_eq!(texts(&events), ["Hello world. Bye"]);
    }
}

#[tokio::test]
async fn response_preserves_citation_metadata_async() {
    let file = |id: &str| Annotation::citation().with("file_id", id);
    let notes = vec![
        source("Source", &[(0, 5), (6, 11)]),
        source("Another title", &[(0, 5)]),
        file("file_123")
            .with("url", "report.pdf")
            .with("additional_properties", json!({"index": 2})),
        file("file_456").with("additional_properties", json!({"index": 3})),
        file("file_789")
            .with("url", "chart.png")
            .with(
                "additional_properties",
                json!({"container_id": "container_1"}),
            )
            .with(
                "annotated_regions",
                json!([{"type": "text_span", "start_index": 6, "end_index": 11}]),
            ),
    ];
    let url = |title: &str, start: u64, end: u64| json!({"type": "url_citation", "url": "https://example.com/source", "title": title, "start_index": start, "end_index": end});
    let expected = json!([
        url("Source", 0, 5),
        url("Source", 6, 11),
        url("Another title", 0, 5),
        {"type": "file_citation", "file_id": "file_123", "index": 2, "filename": "report.pdf"},
        {"type": "file_path", "file_id": "file_456", "index": 3},
        {"type": "container_file_citation", "container_id": "container_1", "file_id": "file_789", "filename": "chart.png", "start_index": 6, "end_index": 11},
    ]);
    // Once with the text, and once in pieces after it.
    let pieces = std::iter::once(Content::text("Hello world"));
    let pieces = pieces.chain(notes.iter().map(|note| text("", vec![note.clone()])));
    let pieces = pieces
        .map(|content| agent_update(Some("m"), vec![content]))
        .collect();
    let whole = vec![agent_update(
        Some("m"),
        vec![text("Hello world", notes.clone())],
    )];

    let agent = ScriptedAgent::new(Act::Stream(whole.clone()));
    let answer = hosting(agent).respond(json!({"input": "test"})).await;
    assert_eq!(answer["output"][0]["content"][0]["annotations"], expected);
    for updates in [whole, pieces] {
        let events = events_of(updates).await;
        let part = of(&events, "response.content_part.done")[0];
        assert_eq!(part["part"]["annotations"], expected);
        assert_eq!(part["part"]["text"], "Hello world");
        let last = &events.last().unwrap()["response"];
        assert_eq!(last["output"][0]["content"][0]["annotations"], expected);
        let added = of(&events, "response.output_text.annotation.added");
        assert_eq!(added.len(), 6);
        for (at, event) in added.iter().enumerate() {
            assert_eq!(event["annotation_index"], at);
            assert_eq!(event["content_index"], 0);
            assert_eq!(event["item_id"], part["item_id"]);
            assert_eq!(event["output_index"], part["output_index"]);
            assert_eq!(event["annotation"], expected[at]);
        }
    }
}

#[tokio::test]
async fn to_item_content_unsupported_annotations_are_skipped() {
    let url = Annotation::citation().with("url", "https://example.com/no-region");
    let half = json!([{"type": "text_span", "start_index": 0}]);
    let notes = vec![
        Annotation(json!({"type": "other"}).as_object().unwrap().clone()),
        Annotation::citation().with("title", "No URL"),
        url.clone(),
        url.with("annotated_regions", half),
    ];
    assert_eq!(notes_of(text("Hello", notes)).await, Vec::<Value>::new());
}

#[tokio::test]
async fn to_item_content_url_citation_without_title_uses_empty_title() {
    let notes = notes_of(text("Hello", vec![source("", &[(0, 5)])])).await;
    assert_eq!(notes[0]["title"], "");
}

#[tokio::test]
async fn to_streaming_response_annotation_only_update_on_current_message_preserves_citation_async()
{
    let words = agent_update(Some("m"), vec![Content::text("Hello")]);
    let note = agent_update(Some("m"), vec![text("", vec![source("Source", &[(0, 5)])])]);
    let events = events_of(vec![words, note]).await;
    let added = of(&events, "response.output_text.annotation.added");
    assert_eq!(added.len(), 1);
    assert_eq!(added[0]["annotation"]["url"], "https://example.com/source");
    assert_eq!(texts(&events), ["Hello"]);
    let last = &events.last().unwrap()["response"]["output"][0]["content"][0];
    assert_eq!(last["annotations"][0]["start_index"], 0);
}

#[tokio::test]
async fn to_streaming_response_annotation_only_update_on_different_message_does_not_attach_to_previous_message_async()
 {
    for (id, author, role) in [
        ("message-2", "first-author", Role::ASSISTANT),
        ("message-1", "second-author", Role::ASSISTANT),
    ] {
        let first = update(
            Some("message-1"),
            Some("first-author"),
            Some(Role::ASSISTANT),
            "Hello",
        );
        let mut second = update(Some(id), Some(author), Some(role), "");
        second.contents = vec![text("", vec![source("Source", &[(0, 5)])])];
        let events = events_of(vec![first, second]).await;
        let hello = of(&events, "response.output_item.done")[0];
        assert_eq!(hello["item"]["content"][0]["text"], "Hello");
        assert_eq!(hello["item"]["content"][0]["annotations"], json!([]));
    }
}
