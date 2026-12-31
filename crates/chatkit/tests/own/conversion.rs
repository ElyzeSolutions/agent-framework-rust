//! Hostile and strange items.

use agent_framework_chatkit::ThreadItemConverter;
use agent_framework_chatkit::types::{
    Attachment, CustomTask, FileAttachment, ImageAttachment, ItemKind, TaskItem, ThreadItem,
    UserMessageContent, UserMessageItem, WidgetItem,
};
use agent_framework_core::types::{Content, ContentKind, Error, ErrorKind, Message, Result};
use agent_framework_testkit::{Logs, in_time};
use bytes::Bytes;
use serde_json::json;

fn item(kind: impl Into<ItemKind>) -> ThreadItem {
    ThreadItem::new("item_1", "thr_1", kind)
}

fn with(attachments: Vec<Attachment>) -> ThreadItem {
    item(UserMessageItem {
        content: vec![UserMessageContent::text("Look")],
        attachments,
        ..UserMessageItem::default()
    })
}

fn file(thread_id: Option<&str>, mime_type: &str) -> FileAttachment {
    FileAttachment {
        id: "atc_1".to_owned(),
        name: "a".to_owned(),
        mime_type: mime_type.to_owned(),
        thread_id: thread_id.map(str::to_owned),
        ..FileAttachment::default()
    }
}

fn loads() -> ThreadItemConverter {
    ThreadItemConverter::with_loader(|_| async { Ok(Bytes::from_static(b"bytes")) })
}

async fn contents(converter: &ThreadItemConverter, item: ThreadItem) -> Vec<Content> {
    let items = [item];
    let messages = in_time(converter.to_agent_input(&items)).await.unwrap();
    messages
        .into_iter()
        .flat_map(|message| message.contents)
        .collect()
}

#[tokio::test]
async fn a_file_of_another_thread_is_not_loaded() {
    let load = |attachment: Attachment| async move {
        assert_eq!(attachment.thread_id(), Some("thr_1"));
        Ok(Bytes::from_static(b"bytes"))
    };
    let own = file(Some("thr_1"), "text/plain").into();
    let foreign = file(Some("thr_2"), "text/plain").into();
    let foreign_image = ImageAttachment {
        id: "atc_2".to_owned(),
        thread_id: Some("thr_2".to_owned()),
        preview_url: "https://example.com/a.png".to_owned(),
        ..ImageAttachment::default()
    };
    let message = with(vec![foreign, own, foreign_image.into()]);
    let contents = contents(&ThreadItemConverter::with_loader(load), message).await;
    let expected = [Content::text("Look"), Content::data(b"bytes", "text/plain")];
    assert_eq!(contents, expected);
}

#[tokio::test]
async fn items_of_two_threads_are_an_error() {
    let mut foreign = with(Vec::new());
    foreign.thread_id = "thr_2".to_owned();
    let items = [with(Vec::new()), foreign];
    let error = ThreadItemConverter::new().to_agent_input(&items).await;
    assert_eq!(error.unwrap_err().kind(), ErrorKind::InvalidValue);
}

#[tokio::test]
async fn a_media_type_cannot_change_the_address() {
    let unknown = "application/octet-stream";
    for (sent, expected) in [
        ("text/plain; charset=utf-8", "text/plain"),
        ("image/svg+xml", "image/svg+xml"),
        ("text/html,<script>", unknown),
        ("a/b/c", unknown),
        ("text/", unknown),
        ("text", unknown),
        ("", unknown),
        ("text/pl ain", unknown),
        ("text/plain\r\nX: y", unknown),
    ] {
        let contents = contents(&loads(), with(vec![file(None, sent).into()])).await;
        assert_eq!(contents[1], Content::data(b"bytes", expected), "{sent:?}");
    }
}

#[tokio::test]
async fn a_failed_load_does_not_log_the_error() {
    let logs = Logs::start();
    let load = |_| async { Err(Error::new(ErrorKind::Storage, "SECRET place")) };
    let converter = ThreadItemConverter::with_loader(load);
    let contents = contents(&converter, with(vec![file(None, "text/plain").into()])).await;
    assert_eq!(contents, [Content::text("Look")]);
    let lines = logs.texts();
    assert!(
        lines.iter().any(|line| line.contains("Storage")),
        "{lines:?}"
    );
    assert!(
        !lines.iter().any(|line| line.contains("SECRET")),
        "{lines:?}"
    );
}

#[tokio::test]
async fn unknown_parts_and_files_are_left_out() {
    let message = json!({
        "id": "u1",
        "thread_id": "thr_1",
        "created_at": "2026-01-02T03:04:05Z",
        "type": "user_message",
        "content": [{"type": "input_newer"}, {"type": "input_text", "text": "Hello"}],
        "attachments": [{"type": "newer", "id": "atc_1"}],
        "inference_options": {},
    });
    let message = serde_json::from_value(message).unwrap();
    assert_eq!(contents(&loads(), message).await, [Content::text("Hello")]);
}

#[tokio::test]
async fn a_quote_counts_only_in_the_last_message() {
    let quoted = |text: &str| {
        item(UserMessageItem {
            content: vec![UserMessageContent::text(text)],
            quoted_text: Some("quote".to_owned()),
            ..UserMessageItem::default()
        })
    };
    let items = [quoted("first"), quoted("second")];
    let messages = ThreadItemConverter::new().to_agent_input(&items).await;
    let texts: Vec<_> = messages.unwrap().iter().map(Message::text).collect();
    let quote = "The user is referring to this in particular:\nquote";
    assert_eq!(texts, ["first", quote, "second"]);
}

#[tokio::test]
async fn a_widget_has_no_empty_fields() -> Result<()> {
    let widget = WidgetItem {
        widget: serde_json::from_value(json!({
            "type": "Card",
            "size": null,
            "children": [{"type": "Text", "value": "a", "color": null}, null],
        }))?,
        copy_text: None,
    };
    let contents = contents(&loads(), item(widget)).await;
    let ContentKind::Text(text) = &contents[0].kind else {
        panic!("not a text: {contents:?}");
    };
    let expected = r#"user:{"children":[{"type":"Text","value":"a"}],"type":"Card"}"#;
    assert!(text.text.ends_with(expected), "{}", text.text);
    Ok(())
}

#[tokio::test]
async fn a_step_needs_only_one_of_title_and_content() {
    let task = |title: Option<&str>, content: Option<&str>| {
        let task = CustomTask {
            title: title.map(str::to_owned),
            content: content.map(str::to_owned),
            ..CustomTask::default()
        };
        item(TaskItem { task: task.into() })
    };
    for step in [task(Some("only"), None), task(None, Some("only"))] {
        let contents = contents(&loads(), step).await;
        let text = contents[0].as_text().unwrap();
        assert!(text.ends_with("<Task>\nonly\n</Task>"), "{text}");
    }
}
