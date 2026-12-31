use agent_framework_chatkit::types::{
    Attachment, CustomTask, FileAttachment, GeneratedImage, GeneratedImageItem, HiddenContextItem,
    ImageAttachment, ItemKind, StructuredInputItem, Task, ThoughtTask, ThreadItem,
    UserMessageContent, UserMessageItem, UserMessageTag,
};
use agent_framework_chatkit::{ConvertThreadItems, ThreadItemConverter, simple_to_agent_input};
use agent_framework_core::BoxFuture;
use agent_framework_core::types::{
    Content, ContentKind, Error, ErrorKind, JsonMap, Message, Result, Role,
};
use agent_framework_testkit::in_time;
use bytes::Bytes;
use serde_json::{Value, json};

mod test_simple_to_agent_input;
mod test_thread_item_converter;

fn item(id: &str, kind: impl Into<ItemKind>) -> ThreadItem {
    ThreadItem::new(id, "thread_1", kind)
}

fn text(text: &str) -> UserMessageContent {
    UserMessageContent::text(text)
}

fn user(content: Vec<UserMessageContent>, attachments: Vec<Attachment>) -> ThreadItem {
    let message = UserMessageItem {
        content,
        attachments,
        ..UserMessageItem::default()
    };
    item("msg_1", message)
}

fn map(value: Value) -> JsonMap {
    serde_json::from_value(value).unwrap()
}

fn john() -> UserMessageTag {
    UserMessageTag {
        id: "tag_1".to_owned(),
        text: "john".to_owned(),
        data: map(json!({"name": "John Doe"})),
        ..UserMessageTag::default()
    }
}

fn file() -> Attachment {
    let file = FileAttachment {
        id: "file_123".to_owned(),
        name: "document.pdf".to_owned(),
        mime_type: "application/pdf".to_owned(),
        ..FileAttachment::default()
    };
    file.into()
}

fn photo(address: &str) -> Attachment {
    let image = ImageAttachment {
        id: "img_123".to_owned(),
        name: "photo.jpg".to_owned(),
        mime_type: "image/jpeg".to_owned(),
        preview_url: address.to_owned(),
        ..ImageAttachment::default()
    };
    image.into()
}

fn step(title: &str, content: &str) -> Task {
    let task = CustomTask {
        title: Some(title.to_owned()),
        content: Some(content.to_owned()),
        ..CustomTask::default()
    };
    task.into()
}

fn thought() -> Task {
    let task = ThoughtTask {
        title: Some("Think".to_owned()),
        content: "Thinking...".to_owned(),
        ..ThoughtTask::default()
    };
    task.into()
}

fn image(url: &str) -> GeneratedImageItem {
    GeneratedImageItem {
        image: Some(GeneratedImage {
            id: "image_1".to_owned(),
            url: url.to_owned(),
        }),
    }
}

async fn convert(items: &[ThreadItem]) -> Vec<Message> {
    let converter = ThreadItemConverter::new();
    in_time(converter.to_agent_input(items)).await.unwrap()
}

async fn convert_with(converter: &dyn ConvertThreadItems, items: &[ThreadItem]) -> Vec<Message> {
    in_time(converter.to_agent_input(items)).await.unwrap()
}

/// The type, the address and the media type of a file.
fn media(content: &Content) -> (&str, &str, Option<&str>) {
    let (ContentKind::Data(body) | ContentKind::Uri(body)) = &content.kind else {
        panic!("not a file: {content:?}");
    };
    (content.type_name(), &body.uri, body.media_type.as_deref())
}

fn texts(messages: &[Message]) -> Vec<String> {
    messages.iter().map(Message::text).collect()
}
