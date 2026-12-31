use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::open_ai_responses_conformance_tests::saying;
use crate::server::{id, kinds, of, streamed, text};

const STORY: &str = "Once upon a time there was a robot named Pixel.";

fn request() -> Value {
    json!({"model": "gpt-4o-mini", "input": "Tell me a short story about a robot.", "max_output_tokens": 200})
}

async fn events() -> Vec<Value> {
    saying(STORY).stream(request()).await
}

fn place(kinds: &[&str], kind: &str) -> usize {
    kinds.iter().position(|other| *other == kind).unwrap()
}

#[tokio::test]
async fn parse_streaming_events_basic_format_success_async() {
    for event in events().await {
        assert!(event["type"].is_string());
        assert!(event["sequence_number"].is_u64());
    }
}

#[tokio::test]
async fn parse_streaming_events_has_correct_event_types_async() {
    let events = events().await;
    let kinds = kinds(&events);
    assert_eq!(kinds[..2], ["response.created", "response.in_progress"]);
    let order = [
        "response.output_item.added",
        "response.content_part.added",
        "response.output_text.delta",
        "response.output_text.done",
        "response.content_part.done",
        "response.output_item.done",
        "response.completed",
    ];
    assert!(
        order.map(|kind| place(&kinds, kind)).is_sorted(),
        "{kinds:?}"
    );
}

#[tokio::test]
async fn parse_streaming_events_deserialize_created_event_success_async() {
    let events = events().await;
    assert_eq!(events[0]["type"], "response.created");
    assert!(id(&events[0]["response"]).starts_with("resp_"));
}

#[tokio::test]
async fn parse_streaming_events_deserialize_in_progress_event_success_async() {
    let events = events().await;
    assert_eq!(events[1]["type"], "response.in_progress");
    assert_eq!(events[1]["response"]["status"], "in_progress");
}

#[tokio::test]
async fn parse_streaming_events_deserialize_output_item_added_success_async() {
    let events = events().await;
    let event = of(&events, "response.output_item.added")[0];
    assert_eq!(event["output_index"], 0);
    assert!(event["item"].is_object());
}

#[tokio::test]
async fn parse_streaming_events_deserialize_content_part_added_success_async() {
    let events = events().await;
    let event = of(&events, "response.content_part.added")[0];
    assert_eq!(
        (&event["output_index"], &event["content_index"]),
        (&json!(0), &json!(0))
    );
    assert!(event["item_id"].is_string() && event["part"].is_object());
}

#[tokio::test]
async fn parse_streaming_events_deserialize_text_delta_success_async() {
    let events = events().await;
    for event in of(&events, "response.output_text.delta") {
        assert_eq!(
            (&event["output_index"], &event["content_index"]),
            (&json!(0), &json!(0))
        );
        assert!(event["item_id"].is_string() && event["delta"].is_string());
    }
}

#[tokio::test]
async fn parse_streaming_events_accumulate_text_deltas_matches_final_text_async() {
    let events = events().await;
    assert_eq!(
        streamed(&events),
        of(&events, "response.output_text.done")[0]["text"]
    );
}

#[tokio::test]
async fn parse_streaming_events_sequence_numbers_are_sequential_async() {
    for (number, event) in events().await.iter().enumerate() {
        assert_eq!(event["sequence_number"], number);
    }
}

#[tokio::test]
async fn parse_streaming_events_final_event_is_terminal_state_async() {
    let events = events().await;
    let kinds = kinds(&events);
    let is_last = |kind: &&&str| {
        [
            "response.completed",
            "response.incomplete",
            "response.failed",
        ]
        .contains(*kind)
    };
    assert_eq!(kinds.iter().filter(is_last).count(), 1);
    assert!(kinds.last().iter().any(is_last));
}

/// The client of `OpenAI` in this framework reads them in its own tests. Here each event has the fields that its kind needs.
#[tokio::test]
async fn parse_streaming_events_all_events_can_be_deserialized_async() {
    for event in events().await {
        let fields: &[&str] = match event["type"].as_str().unwrap() {
            "response.created" | "response.in_progress" | "response.completed" => &["response"],
            "response.output_item.added" | "response.output_item.done" => &["item", "output_index"],
            "response.content_part.added" | "response.content_part.done" => {
                &["item_id", "part", "output_index", "content_index"]
            }
            "response.output_text.delta" => &[
                "item_id",
                "delta",
                "logprobs",
                "output_index",
                "content_index",
            ],
            "response.output_text.done" => &[
                "item_id",
                "text",
                "logprobs",
                "output_index",
                "content_index",
            ],
            other => panic!("{other}"),
        };
        let missing = fields.iter().find(|field| event.get(**field).is_none());
        assert_eq!(missing, None, "{event}");
    }
}

#[tokio::test]
async fn parse_streaming_events_id_consistency_valid_async() {
    let events = events().await;
    let responses = events.iter().filter_map(|event| event.get("response"));
    let answers: BTreeSet<_> = responses.map(id).collect();
    assert_eq!(answers.len(), 1);
    let items = events.iter().filter_map(|event| event["item_id"].as_str());
    let items: BTreeSet<_> = items.collect();
    assert_eq!(items.len(), 1);
    assert!(items.first().unwrap().starts_with("msg_"));
}

#[tokio::test]
async fn parse_streaming_events_index_consistency_valid_async() {
    for event in events().await {
        for field in ["output_index", "content_index"] {
            if let Some(index) = event.get(field) {
                assert_eq!(index, 0);
            }
        }
    }
}

#[tokio::test]
async fn parse_streaming_events_response_object_evolution_valid_async() {
    let events = events().await;
    let created = &events[0]["response"];
    assert_eq!(
        (&created["status"], &created["output"]),
        (&json!("in_progress"), &json!([]))
    );
    assert_eq!(events[1]["response"]["status"], "in_progress");
    let last = &events.last().unwrap()["response"];
    assert_eq!(
        (&last["status"], text(last).as_str()),
        (&json!("completed"), STORY)
    );
    assert_eq!(last["usage"]["total_tokens"], 43);
}

#[tokio::test]
async fn parse_streaming_events_sse_format_compliance_valid_async() {
    let mut body = request();
    body["stream"] = json!(true);
    let answer = saying(STORY).post("/responses", &body).await;
    assert!(answer.text.ends_with("\n\n"));
    for block in answer.text.trim_end().split("\n\n") {
        let lines = block.lines().collect::<Vec<_>>();
        assert!(lines[0].starts_with("event: response."), "{block}");
        let data: Value = serde_json::from_str(lines[1].strip_prefix("data: ").unwrap()).unwrap();
        assert_eq!(lines[0].strip_prefix("event: ").unwrap(), data["type"]);
        assert_eq!(lines.len(), 2);
    }
}

#[tokio::test]
async fn parse_streaming_events_event_pairing_valid_async() {
    let events = events().await;
    for part in ["output_item", "content_part"] {
        let added = of(&events, &format!("response.{part}.added")).len();
        assert_eq!(added, of(&events, &format!("response.{part}.done")).len());
        assert_eq!(added, 1);
    }
}

#[tokio::test]
async fn parse_streaming_events_no_duplicate_sequence_numbers_valid_async() {
    let events = events().await;
    let numbers: BTreeSet<_> = events
        .iter()
        .map(|event| event["sequence_number"].as_u64())
        .collect();
    assert_eq!(numbers.len(), events.len());
}
