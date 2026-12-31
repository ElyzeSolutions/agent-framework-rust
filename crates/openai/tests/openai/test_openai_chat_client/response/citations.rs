//! Citations of files and addresses.

use agent_framework_ag_ui::{AgUiAgent, EventKind, RequestFacts};
use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Annotation, ChatResponse, ChatResponseUpdate, Content};
use agent_framework_openai::response::read_events;
use agent_framework_testkit::in_time;
use agent_framework_transport::Body;
use futures_util::StreamExt as _;
use http::StatusCode;
use serde_json::{Value, json};

use super::structured::OutputStruct;
use crate::answers::{
    body, contents, context, delta, last_update, only, props, run, stream, stream_with, to_json,
    update,
};
use crate::requests::{Service, client_of};

const TEXT: &str = "The answer is in the document.";

fn part_done(item_id: &str, content_index: u32, text: &str, annotations: Value) -> Value {
    json!({
        "type": "response.content_part.done",
        "item_id": item_id,
        "output_index": 0,
        "content_index": content_index,
        "part": {"type": "output_text", "text": text, "annotations": annotations},
    })
}

fn item_done(text: &str, annotations: Value) -> Value {
    json!({
        "type": "response.output_item.done",
        "output_index": 0,
        "item": {
            "type": "message",
            "id": "msg_citations",
            "role": "assistant",
            "status": "completed",
            "content": [{"type": "output_text", "text": text, "annotations": annotations}],
        },
    })
}

fn annotation_added(number: u32, annotation: Value) -> Value {
    json!({
        "type": "response.output_text.annotation.added",
        "item_id": "msg_citations",
        "output_index": 0,
        "content_index": 0,
        "annotation_index": number,
        "annotation": annotation,
    })
}

fn annotations(content: &Content) -> &[Annotation] {
    content.annotations.as_deref().unwrap_or_default()
}

fn to_value(annotation: &Annotation) -> Value {
    Value::Object(annotation.0.clone())
}

#[test]
fn test_response_content_creation_with_annotations() {
    let contents = contents(json!([{
        "type": "message",
        "content": [{
            "type": "output_text",
            "text": "Text with annotations.",
            "annotations": [{
                "type": "file_citation",
                "file_id": "file_123",
                "filename": "document.pdf",
                "index": 0,
            }],
        }],
    }]));
    let content = only(&contents);
    assert_eq!(content.as_text(), Some("Text with annotations."));
    let [annotation] = annotations(content) else {
        panic!("{content:?}")
    };
    assert_eq!(
        to_value(annotation),
        json!({
            "type": "citation",
            "file_id": "file_123",
            "url": "document.pdf",
            "additional_properties": {"index": 0},
        })
    );
}

#[test]
fn test_streamed_file_citation_coalesces_onto_surrounding_text() {
    let citation = json!({
        "type": "file_citation",
        "file_id": "file-abc",
        "filename": "guidelines.md",
        "index": 5,
    });
    let contents = stream(&[
        delta("output_text", "msg_citations", "Hello world."),
        annotation_added(0, citation),
    ])
    .contents();
    let merged = only(&contents);
    assert_eq!(merged.as_text(), Some("Hello world."));
    let [annotation] = annotations(merged) else {
        panic!("{merged:?}")
    };
    assert_eq!(annotation.text("file_id"), Some("file-abc"));
}

/// The end of a text that is out already. Python looks at the end alone; here a text that nobody has seen is shown.
fn after_its_text(end: Value) -> ChatResponseUpdate {
    last_update(&[delta("output_text", "msg_citations", TEXT), end])
}

#[test]
fn test_streaming_completed_text_preserves_annotations_without_replaying_text() {
    let address = "https://example.sharepoint.com/sites/docs/document.pdf";
    let span = json!([{"type": "text_span", "start_index": 21, "end_index": 29}]);
    let cases = [
        (
            json!({
                "type": "url_citation",
                "url": address,
                "title": "Document",
                "start_index": 21,
                "end_index": 29,
            }),
            json!({"url": address, "title": "Document", "annotated_regions": span}),
        ),
        (
            json!({
                "type": "file_citation",
                "file_id": "file-123",
                "filename": "document.pdf",
                "index": 21,
            }),
            json!({"file_id": "file-123", "url": "document.pdf"}),
        ),
        (
            json!({"type": "file_path", "file_id": "file-123", "index": 21}),
            json!({"file_id": "file-123"}),
        ),
        (
            json!({
                "type": "container_file_citation",
                "file_id": "file-123",
                "container_id": "container-123",
                "filename": "document.pdf",
                "start_index": 21,
                "end_index": 29,
            }),
            json!({"file_id": "file-123", "url": "document.pdf", "annotated_regions": span}),
        ),
    ];
    for (source, expected) in cases {
        for event in [
            part_done("msg_citations", 0, TEXT, json!([source])),
            item_done(TEXT, json!([source])),
        ] {
            let update = after_its_text(event);
            let content = only(&update.contents);
            assert_eq!(content.as_text(), Some(""));
            let [annotation] = annotations(content) else {
                panic!("{content:?}")
            };
            let mut found = to_value(annotation);
            let more = found["additional_properties"].take();
            assert_eq!(more["annotation_index"], 0);
            let mut expected = expected.clone();
            expected["type"] = json!("citation");
            expected["additional_properties"] = json!(null);
            assert_eq!(found, expected);
        }
    }
}

#[test]
fn test_streaming_completed_annotations_are_deduplicated_per_occurrence() {
    let citation = |start: u32, end: u32| {
        json!({
            "type": "url_citation",
            "url": "https://example.sharepoint.com/document.pdf",
            "title": "Document",
            "start_index": start,
            "end_index": end,
        })
    };
    let both = json!([citation(0, 3), citation(21, 29)]);
    for mode in ["create", "retrieve", "structured"] {
        let text = if mode == "structured" {
            r#"{"location": "Seattle", "weather": "Clear"}"#
        } else {
            TEXT
        };
        let mut context = context();
        context.continues = (mode == "retrieve").then(|| "resp_citations".into());
        let done = part_done("msg_citations", 0, text, both.clone());
        let events = [
            delta("output_text", "msg_citations", text),
            annotation_added(0, citation(0, 3)),
            done.clone(),
            item_done(text, both.clone()),
            done,
        ];
        let read = stream_with(&events, context);

        assert_eq!(read.answer().text(), text);
        let contents = read.contents();
        let starts: Vec<_> = annotations(only(&contents))
            .iter()
            .map(|annotation| annotation.0["annotated_regions"][0]["start_index"].clone())
            .collect();
        assert_eq!(starts, [0, 21]);
        let sent = read.updates.iter().flat_map(|update| &update.contents);
        assert_eq!(
            sent.map(|content| annotations(content).len())
                .sum::<usize>(),
            2
        );
        if mode == "structured" {
            let value: OutputStruct = read.answer().parse().unwrap().unwrap();
            assert_eq!(value.location, "Seattle");
        }
    }
}

#[test]
fn test_streaming_completed_annotations_do_not_share_state_between_requests() {
    let citation = json!({
        "type": "file_citation",
        "file_id": "file-123",
        "filename": "document.pdf",
        "index": 0,
    });
    let body = body(&[
        part_done("msg_citations", 0, TEXT, json!([citation, citation])),
        part_done("msg_citations", 1, TEXT, json!([citation])),
        part_done("msg_other", 0, TEXT, json!([citation])),
        json!({"type": "response.completed", "response": {"status": "completed"}}),
    ]);
    // Both answers arrive in small parts, one after the other in turns.
    let answer = async || -> ChatResponse {
        let parts: Vec<_> = body.as_bytes().chunks(40).map(<[u8]>::to_vec).collect();
        let parts = futures_util::stream::iter(parts).then(async |part| {
            tokio::task::yield_now().await;
            Ok(part.into())
        });
        read_events(Body::stream(parts), context())
            .finish()
            .await
            .unwrap()
    };
    let answers = run(futures_util::future::join(answer(), answer()));
    for answer in [answers.0, answers.1] {
        let counts: Vec<Vec<_>> = answer
            .messages
            .iter()
            .map(|message| {
                message
                    .contents
                    .iter()
                    .map(|it| annotations(it).len())
                    .collect()
            })
            .collect();
        assert_eq!(counts, [vec![2, 1], vec![1]]);
    }
}

#[test]
fn test_streaming_completed_text_without_annotations_emits_no_content() {
    let end = part_done("msg_citations", 0, TEXT, json!([]));
    assert_eq!(after_its_text(end).contents, []);
}

/// Reads one citation event, and checks the citation. `None` stands for no content.
fn check_added(number: u32, source: Value, expected: Option<Value>) {
    let update = update(annotation_added(number, source));
    let Some(expected) = expected else {
        assert_eq!(update.contents, []);
        return;
    };
    let content = only(&update.contents);
    assert_eq!(
        props(content),
        json!({"openai": {"item_id": "msg_citations", "content_index": 0}})
    );
    let found = to_json(content);
    assert_eq!(found["type"], "text");
    assert_eq!(found["annotations"], json!([expected]));
}

#[test]
fn test_streaming_annotation_added_with_file_path() {
    check_added(
        0,
        json!({"type": "file_path", "file_id": "file-abc123", "index": 42}),
        Some(json!({
            "type": "citation",
            "file_id": "file-abc123",
            "additional_properties": {"annotation_index": 0, "index": 42},
        })),
    );
}

#[test]
fn test_streaming_annotation_added_with_file_citation() {
    check_added(
        1,
        json!({
            "type": "file_citation",
            "file_id": "file-xyz789",
            "filename": "sample.txt",
            "index": 15,
        }),
        Some(json!({
            "type": "citation",
            "file_id": "file-xyz789",
            "url": "sample.txt",
            "additional_properties": {"annotation_index": 1, "index": 15},
        })),
    );
}

#[test]
fn test_streaming_annotation_added_with_container_file_citation() {
    check_added(
        2,
        json!({
            "type": "container_file_citation",
            "file_id": "file-container123",
            "container_id": "container-456",
            "filename": "data.csv",
            "start_index": 10,
            "end_index": 50,
        }),
        Some(json!({
            "type": "citation",
            "file_id": "file-container123",
            "url": "data.csv",
            "annotated_regions": [{"type": "text_span", "start_index": 10, "end_index": 50}],
            "additional_properties": {"annotation_index": 2, "container_id": "container-456"},
        })),
    );
}

#[test]
fn test_streaming_annotation_added_with_url_citation() {
    let get_url =
        "https://example.search.windows.net/indexes/docs/documents/doc-123?api-version=2024-07-01";
    let url = "https://example.sharepoint.com/sites/my-site/doc.pdf";
    check_added(
        0,
        json!({
            "type": "url_citation",
            "url": url,
            "get_url": get_url,
            "title": "doc.pdf",
            "start_index": 100,
            "end_index": 112,
        }),
        Some(json!({
            "type": "citation",
            "title": "doc.pdf",
            "url": url,
            "annotated_regions": [{"type": "text_span", "start_index": 100, "end_index": 112}],
            "additional_properties": {"annotation_index": 0, "get_url": get_url},
        })),
    );
}

#[test]
fn test_streaming_annotation_added_with_url_citation_no_url() {
    let source = json!({"type": "url_citation", "title": "doc.pdf"});
    check_added(0, source, None);
}

#[test]
fn test_streaming_annotation_added_with_url_citation_no_indices() {
    check_added(
        0,
        json!({"type": "url_citation", "url": "https://example.com", "title": "Example"}),
        Some(json!({
            "type": "citation",
            "title": "Example",
            "url": "https://example.com",
            "additional_properties": {"annotation_index": 0},
        })),
    );
}

#[test]
fn test_streaming_annotation_added_with_unknown_type() {
    let source = json!({"type": "some_future_annotation_type", "data": "test"});
    check_added(0, source, None);
}

/// The citations come one time to a screen: they are in the end of the part, in the end of the message, and perhaps in an event of
/// their own.
#[tokio::test]
async fn test_completed_sharepoint_citations_reach_agui_stream() {
    let url = "https://example.sharepoint.com/document.pdf";
    let citation = json!({
        "type": "url_citation", "title": "Document", "url": url, "start_index": 21, "end_index": 29,
    });
    for with_added_event in [false, true] {
        let mut events = vec![delta("output_text", "msg_citations", TEXT)];
        if with_added_event {
            events.push(annotation_added(0, citation.clone()));
        }
        events.push(part_done("msg_citations", 0, TEXT, json!([citation])));
        events.push(item_done(TEXT, json!([citation])));
        // Without it the answer counts as cut. Python does not look at this.
        events.push(json!({"type": "response.completed", "response": {"status": "completed"}}));
        let service = Service::with_text(StatusCode::OK, body(&events));
        let agent = ChatAgent::builder(client_of(&service)).name("grounded-assistant");
        let agent = AgUiAgent::new(agent.build().unwrap());
        let input = json!({
            "thread_id": "thread-citations",
            "run_id": "run-citations",
            "messages": [{"role": "user", "content": "Find the document."}],
        });
        let run = agent.run(serde_json::from_value(input).unwrap(), RequestFacts::new());
        let events: Vec<_> = in_time(run.collect::<Vec<_>>()).await;
        let events: Vec<_> = events
            .into_iter()
            .map(|event| event.unwrap().kind)
            .collect();

        let (mut text, mut text_id) = (String::new(), None);
        let (mut notes, mut end) = (Vec::new(), None);
        for (place, event) in events.iter().enumerate() {
            match event {
                EventKind::TextMessageContent { message_id, delta } => {
                    text.push_str(delta);
                    text_id.get_or_insert(message_id);
                }
                EventKind::Custom { name, value } if name == "annotations" => {
                    notes.push((place, value));
                }
                EventKind::RunFinished { .. } => end = Some(place),
                _ => {}
            }
        }
        assert_eq!(text, TEXT);
        let [(place, value)] = notes[..] else {
            panic!("one event with citations: {notes:?}");
        };
        assert_eq!(value["messageId"], text_id.unwrap().as_str());
        let expected = json!([{
            "type": "citation",
            "title": "Document",
            "url": url,
            "annotated_regions": [{"type": "text_span", "start_index": 21, "end_index": 29}],
            "additional_properties": {"annotation_index": 0},
        }]);
        assert_eq!(value["annotations"], expected);
        assert!(place < end.unwrap());
    }
}
