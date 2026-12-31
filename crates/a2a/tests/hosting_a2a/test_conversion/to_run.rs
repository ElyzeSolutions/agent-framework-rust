//! From a message to a run.

use agent_framework_a2a::{Modes, a2a_to_run};

use super::*;

/// The run asks for a stream unless the program changes it.
#[test]
fn test_a2a_to_run_converts_supported_parts() {
    let mut text = Part::text("hello");
    text.metadata = serde_json::from_value(json!({"source": "text"})).unwrap();
    let mut sent = message(vec![
        text,
        Part::url("https://example.com/image.png").with_media_type("image/png"),
        Part::raw(b"audio".to_vec()).with_media_type("audio/wav"),
        Part::data(json!("structured")),
    ]);
    sent.metadata = serde_json::from_value(json!({"tenant_value": "kept"})).unwrap();

    let run = a2a_to_run(&sent, None).unwrap();

    assert_eq!(run.delivery, agent_framework_core::Delivery::Streamed);
    assert_eq!(run.input.len(), 1);
    let read = &run.input[0];
    assert_eq!(read.role, OwnRole::USER);
    assert_eq!(read.message_id.as_deref(), Some("message-1"));
    let kept = json!({"tenant_value": "kept"});
    let expected = json!({"a2a": kept, "a2a_metadata": kept});
    assert_eq!(json!(read.additional_properties), expected);
    let kinds: Vec<_> = read.contents.iter().map(Content::type_name).collect();
    assert_eq!(kinds, ["text", "uri", "data", "text"]);
    let source = &read.contents[0].additional_properties;
    assert_eq!(json!(source), json!({"source": "text"}));
    let uri = |at: usize| json!(read.contents[at])["uri"].clone();
    assert_eq!(uri(1), "https://example.com/image.png");
    assert_eq!(uri(2), "data:audio/wav;base64,YXVkaW8=");
    assert_eq!(json!(read.contents[3])["text"], "\"structured\"");
}

#[test]
fn test_a2a_to_run_rejects_empty_message() {
    let error = a2a_to_run(&message(Vec::new()), None).err().unwrap();
    assert!(error.message().contains("no supported"), "{error}");
}

fn refusal(sent: &WireMessage, modes: &Modes) -> String {
    let error = a2a_to_run(sent, Some(modes)).err().unwrap();
    error.message().to_owned()
}

#[test]
fn test_a2a_to_run_validates_advertised_input_modes() {
    let sound = Part::raw(b"audio".to_vec()).with_media_type("audio/wav");
    let sound = message(vec![sound]);
    assert!(refusal(&sound, &modes(["text"])).contains("audio/wav"));
    a2a_to_run(&sound, Some(&modes([" audio/* "]))).unwrap();
}

#[test]
fn test_a2a_to_run_validates_url_part_input_modes() {
    let bytes = "application/octet-stream";
    let untyped = message(vec![Part::url("https://example.com/file")]);
    assert!(refusal(&untyped, &modes(["text"])).contains(bytes));
    a2a_to_run(&untyped, None).unwrap();

    let typed = Part::url("https://example.com/a.png").with_media_type("image/png");
    a2a_to_run(&message(vec![typed]), Some(&modes(["image/*"]))).unwrap();

    let inside = message(vec![Part::url("data:image/png;base64,iVBORw0KGgo=")]);
    a2a_to_run(&inside, Some(&modes(["image/*"]))).unwrap();
    assert!(refusal(&inside, &modes(["text"])).contains("image/png"));

    let wrong = message(vec![Part::url("data:not-a-media-type")]);
    assert!(refusal(&wrong, &modes(["image/*"])).contains(bytes));
}
