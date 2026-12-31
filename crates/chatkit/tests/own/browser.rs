//! What the browser gets.

use agent_framework_chatkit::types::{Thread, ThreadItem, ThreadStreamEvent};
use serde_json::{Value, json};

fn item(id: &str, fields: Value) -> ThreadItem {
    let mut fields = fields;
    fields["id"] = json!(id);
    fields["thread_id"] = json!("thr_1");
    fields["created_at"] = json!("2026-01-02T03:04:05Z");
    serde_json::from_value(fields).unwrap()
}

fn with_file() -> ThreadItem {
    let file = |kind: &str| {
        json!({
            "type": kind,
            "id": "atc_1",
            "name": "a",
            "mime_type": "image/png",
            "preview_url": "https://example.com/a.png",
            "metadata": {"place": "SECRET"},
        })
    };
    let fields = json!({
        "type": "user_message",
        "content": [],
        "attachments": [file("file"), file("image"), file("newer")],
        "inference_options": {},
    });
    item("u1", fields)
}

fn hidden() -> [ThreadItem; 3] {
    [
        item(
            "h1",
            json!({"type": "hidden_context_item", "content": "SECRET"}),
        ),
        item(
            "h2",
            json!({"type": "sdk_hidden_context", "content": "SECRET"}),
        ),
        item("h3", json!({"type": "hidden_newer", "content": "SECRET"})),
    ]
}

#[test]
fn an_event_has_nothing_that_is_only_for_the_program() {
    let [first, second, third] = hidden();
    let thread = json!({
        "id": "thr_1",
        "created_at": "2026-01-02T03:04:05Z",
        "items": {"data": [with_file(), first, second, third]},
    });
    let thread: Thread = serde_json::from_value(thread).unwrap();
    for event in [
        json!({"type": "thread.created", "thread": thread}),
        json!({"type": "thread.updated", "thread": thread}),
        json!({"type": "thread.item.added", "item": with_file()}),
        json!({"type": "thread.item.done", "item": with_file()}),
        json!({"type": "thread.item.replaced", "item": with_file()}),
    ] {
        let event: ThreadStreamEvent = serde_json::from_value(event).unwrap();
        let sent = serde_json::to_string(&event.for_browser().unwrap()).unwrap();
        assert!(sent.contains("atc_1"), "{sent}");
        assert!(!sent.contains("SECRET"), "{sent}");
    }
}

#[test]
fn a_hidden_item_gives_no_event() {
    for item in hidden() {
        for kind in [
            "thread.item.added",
            "thread.item.done",
            "thread.item.replaced",
        ] {
            let event = json!({"type": kind, "item": item});
            let event: ThreadStreamEvent = serde_json::from_value(event).unwrap();
            assert_eq!(event.for_browser(), None);
        }
    }
}

#[test]
fn a_debug_text_has_no_address_for_an_upload() {
    let file = json!({
        "type": "file",
        "id": "atc_1",
        "name": "a",
        "mime_type": "text/plain",
        "upload_descriptor": {
            "url": "https://example.com/?sig=SECRET",
            "method": "PUT",
            "headers": {"x-key": "SECRET"},
        },
    });
    let fields = json!({
        "type": "user_message",
        "content": [],
        "attachments": [file],
        "inference_options": {},
    });
    let text = format!("{:?}", item("u1", fields));
    assert!(text.contains("PUT"), "{text}");
    assert!(!text.contains("SECRET"), "{text}");
}
