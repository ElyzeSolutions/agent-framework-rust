use agent_framework_core::types::Content;
use agent_framework_testkit::{Act, ScriptedAgent, agent_update};
use serde_json::{Value, json};

use crate::server::{hosting, kinds, of};

async fn events_of(contents: Vec<Content>) -> Vec<Value> {
    let agent = ScriptedAgent::new(Act::Stream(vec![agent_update(Some("m"), contents)]));
    let events = hosting(agent).stream(json!({"input": "test"})).await;
    for (number, event) in events.iter().enumerate() {
        assert_eq!(event["sequence_number"], number);
    }
    assert_eq!(
        kinds(&events)[..2],
        ["response.created", "response.in_progress"]
    );
    assert_eq!(events.last().unwrap()["type"], "response.completed");
    events
}

fn added(events: &[Value]) -> Vec<(&str, u64)> {
    let added = of(events, "response.output_item.added").into_iter();
    let row = |event: &'_ Value| event["output_index"].as_u64().unwrap();
    added
        .map(|event| (event["item"]["type"].as_str().unwrap(), row(event)))
        .collect()
}

/// The parts of the finished messages.
fn parts(events: &[Value]) -> Vec<Value> {
    let done = of(events, "response.output_item.done").into_iter();
    let parts = done
        .filter_map(|event| event["item"]["content"].as_array())
        .flatten();
    parts.cloned().collect()
}

/// The one part of the message with this content.
async fn part(content: Content) -> Value {
    let events = events_of(vec![content]).await;
    let expected = [
        "response.output_item.added",
        "response.content_part.added",
        "response.content_part.done",
        "response.output_item.done",
    ];
    assert_eq!(kinds(&events)[2..6], expected);
    parts(&events).remove(0)
}

fn picture(uri: &str) -> Content {
    Content::uri(uri, Some("image/jpeg")).unwrap()
}

const PICTURE: &str = "https://example.com/image.jpg";

#[tokio::test]
async fn text_reasoning_content_generates_reasoning_item_success_async() {
    let events = events_of(vec![
        Content::reasoning("Add"),
        Content::text("The sum is 129"),
    ])
    .await;
    assert_eq!(added(&events), [("reasoning", 0), ("message", 1)]);
    let first = of(&events, "response.output_item.done")[0];
    assert_eq!(
        (&first["item"]["type"], &first["output_index"]),
        (&json!("reasoning"), &json!(0))
    );
}

#[tokio::test]
async fn text_reasoning_content_emits_correct_event_sequence_success_async() {
    let events = events_of(vec![Content::reasoning("step"), Content::text("Result")]).await;
    let kinds = kinds(&events);
    let items = kinds
        .iter()
        .filter(|kind| kind.starts_with("response.output_item"));
    let expected =
        ["added", "done", "added", "done"].map(|end| format!("response.output_item.{end}"));
    assert!(items.eq(expected.iter()), "{kinds:?}");
}

#[tokio::test]
async fn text_reasoning_content_output_index_incremented_success_async() {
    let events = events_of(vec![
        Content::reasoning("thinking..."),
        Content::text("Answer"),
    ])
    .await;
    assert_eq!(added(&events), [("reasoning", 0), ("message", 1)]);
}

/// .NET shows a failure as a refusal. The reference is Python, where it is a text.
#[tokio::test]
async fn error_content_generates_refusal_item_success_async() {
    let events = events_of(vec![Content::error("I cannot assist with that request.")]).await;
    let part = &parts(&events)[0];
    assert_eq!(part["type"], "output_text");
    assert_eq!(part["text"], "I cannot assist with that request.");
}

#[tokio::test]
async fn error_content_emits_correct_event_sequence_success_async() {
    let events = events_of(vec![Content::error("Access denied.")]).await;
    let kinds = kinds(&events);
    let place = |kind: &str| kinds.iter().position(|other| *other == kind).unwrap();
    let steps = [
        place("response.output_item.added"),
        place("response.content_part.added"),
        place("response.content_part.done"),
        place("response.output_item.done"),
    ];
    assert!(steps.is_sorted(), "{kinds:?}");
}

#[tokio::test]
async fn image_content_uri_content_generates_image_item_success_async() {
    let part = part(picture(PICTURE)).await;
    assert_eq!(
        (&part["type"], &part["image_url"]),
        (&json!("input_image"), &json!(PICTURE))
    );
}

#[tokio::test]
async fn image_content_data_content_generates_image_item_success_async() {
    let uri = "data:image/png;base64,iVBORw0KGgo=";
    assert_eq!(
        part(Content::uri(uri, None).unwrap()).await["image_url"],
        uri
    );
}

#[tokio::test]
async fn image_content_with_detail_property_includes_detail_success_async() {
    let content = picture(PICTURE).with_property("detail", "high");
    assert_eq!(part(content).await["detail"], "high");
}

#[tokio::test]
async fn audio_content_various_formats_generates_correct_format_success_async() {
    for (kind, format) in [
        ("audio/mpeg", "mp3"),
        ("audio/wav", "wav"),
        ("audio/opus", "opus"),
        ("audio/aac", "aac"),
        ("audio/flac", "flac"),
        ("audio/pcm", "pcm16"),
        ("audio/unknown", "mp3"),
    ] {
        let part = part(Content::uri(format!("data:{kind};base64,AQIDBA=="), None).unwrap()).await;
        let sound =
            json!({"type": "input_audio", "input_audio": {"data": "AQIDBA==", "format": format}});
        assert_eq!(part, sound);
    }
}

#[tokio::test]
async fn hosted_file_content_generates_file_item_success_async() {
    let part = part(Content::hosted_file("file-abc123")).await;
    assert_eq!(
        part,
        json!({"type": "input_file", "file_id": "file-abc123"})
    );
}

const NOTES: &str = "data:text/plain;base64,SGVsbG8=";

fn named(uri: &str, name: &str) -> Content {
    let mut json = Content::uri(uri, None).unwrap().to_json();
    json.insert("name".to_owned(), json!(name));
    Content::from_json(json).unwrap()
}

#[tokio::test]
async fn file_content_followed_by_media_preserves_attachment_types_async() {
    for (kind, expected) in [("image/png", "input_image"), ("audio/wav", "input_audio")] {
        let media = Content::uri(format!("data:{kind};base64,AQI="), None).unwrap();
        let parts = parts(&events_of(vec![named(NOTES, "notes.txt"), media]).await);
        let file = json!({"type": "input_file", "file_data": NOTES, "filename": "notes.txt"});
        assert_eq!(parts[0], file);
        assert_eq!(parts[1]["type"], expected);
    }
}

#[tokio::test]
async fn file_content_with_data_uri_generates_file_item_success_async() {
    let uri = "data:application/pdf;base64,JVBERi0xLjQK";
    let part = part(named(uri, "document.pdf")).await;
    assert_eq!(
        (&part["file_data"], &part["filename"]),
        (&json!(uri), &json!("document.pdf"))
    );
}

/// The API needs a name together with the bytes, so a file without one gets a general name.
#[tokio::test]
async fn file_content_without_filename_generates_file_item_without_filename_success_async() {
    let part = part(Content::uri(NOTES, None).unwrap()).await;
    assert_eq!(
        (&part["file_data"], &part["filename"]),
        (&json!(NOTES), &json!("file"))
    );
}

#[tokio::test]
async fn mixed_content_images_and_audio_keep_their_payloads_async() {
    let sound = "data:audio/wav;base64,AQI=";
    let events = events_of(vec![
        picture(PICTURE),
        Content::uri("data:image/png;base64,AQI=", None).unwrap(),
        Content::uri(sound, None).unwrap(),
        picture(PICTURE),
        Content::uri("https://example.com/notes.txt", Some("text/plain")).unwrap(),
        Content::text("Summary."),
    ])
    .await;
    let parts = parts(&events);
    assert_eq!(parts[0]["image_url"], PICTURE);
    assert_eq!(parts[1]["image_url"], "data:image/png;base64,AQI=");
    assert_eq!(parts[2]["input_audio"]["data"], "AQI=");
    assert_eq!(parts[3]["image_url"], PICTURE);
    assert_eq!(parts[4]["file_url"], "https://example.com/notes.txt");
    assert_eq!(parts[5]["text"], "Summary.");
}

/// In .NET each content is an item. In Rust the contents of one message are its parts, as the service does it.
#[tokio::test]
async fn mixed_content_text_and_image_generates_multiple_items_success_async() {
    let events = events_of(vec![Content::text("See:"), picture(PICTURE)]).await;
    assert_eq!(parts(&events).len(), 2);
}

#[tokio::test]
async fn mixed_content_error_and_text_generates_multiple_items_success_async() {
    let events = events_of(vec![
        Content::error("It broke."),
        Content::function_result("call-1", "ok"),
        Content::text("Go on"),
    ])
    .await;
    assert_eq!(added(&events).len(), 3);
}

/// `events_of` checks the numbers of all events, and `part` the order of the events of one part.
#[tokio::test]
async fn error_content_sequence_numbers_are_correct_success_async() {
    let events = events_of(vec![Content::error("Error message")]).await;
    assert!(events.len() > 4);
}

#[tokio::test]
async fn image_content_emits_correct_event_sequence_success_async() {
    assert_eq!(part(picture(PICTURE)).await["type"], "input_image");
}

async fn sound(kind: &str) -> Value {
    part(Content::data([1, 2], kind)).await["input_audio"].clone()
}

#[tokio::test]
async fn audio_content_mp3_format_generates_audio_item_success_async() {
    assert_eq!(
        sound("audio/mpeg").await,
        json!({"data": "AQI=", "format": "mp3"})
    );
}

#[tokio::test]
async fn audio_content_wav_format_generates_correct_format_success_async() {
    assert_eq!(sound("audio/wav").await["format"], "wav");
}

#[tokio::test]
async fn hosted_file_content_emits_correct_event_sequence_success_async() {
    assert_eq!(
        part(Content::hosted_file("file-xyz789")).await["file_id"],
        "file-xyz789"
    );
}
