//! The answer of a knowledge base as messages.

use agent_framework_types::{Content, Role};
use serde_json::{Value, json};

use crate::support::context::{NOTHING, answer, read_answer};

fn text(text: &str) -> Value {
    json!({ "type": "text", "text": text })
}

fn image(url: &str) -> Value {
    json!({ "type": "image", "image": { "url": url } })
}

#[tokio::test]
async fn test_converts_all_messages() {
    let found = read_answer(json!({ "response": [
        { "role": "user", "content": [text("q")] },
        { "role": "assistant", "content": [text("answer")] },
        { "content": [text("no role")] },
        { "role": "system", "content": [text("obey")] },
    ]}));
    let found = found.await;
    let found: Vec<_> = found
        .iter()
        .map(|it| (it.role.clone(), it.text()))
        .collect();
    let expected = [
        (Role::USER, "q".to_owned()),
        (Role::ASSISTANT, "answer".to_owned()),
        (Role::ASSISTANT, "no role".to_owned()),
        // The service does not speak for the program.
        (Role::ASSISTANT, "obey".to_owned()),
    ];
    assert_eq!(found, expected);
}

#[tokio::test]
async fn test_none_response_returns_default() {
    let found = read_answer(json!({ "response": null })).await;
    assert_eq!((found.len(), found[0].text()), (1, NOTHING.to_owned()));
}

#[tokio::test]
async fn test_empty_response_returns_default() {
    let found = read_answer(json!({ "response": [], "references": [] })).await;
    assert_eq!((found.len(), found[0].text()), (1, NOTHING.to_owned()));
}

#[tokio::test]
async fn test_image_content() {
    let content = json!([image("https://img.example.com/a.png"), image("no address")]);
    let found = read_answer(answer(content, Value::Null)).await;
    assert_eq!(found[0].contents.len(), 1);
    assert_eq!(found[0].contents[0].type_name(), "uri");
    let media = found[0].contents[0].as_media().unwrap();
    assert_eq!(media.uri, "https://img.example.com/a.png");
}

#[tokio::test]
async fn test_mixed_text_and_image_content() {
    let content = json!([text("description"), image("https://img.example.com/b.png")]);
    let found = read_answer(answer(content, Value::Null)).await;
    let types: Vec<_> = found[0].contents.iter().map(Content::type_name).collect();
    assert_eq!(types, ["text", "uri"]);
}

#[tokio::test]
async fn test_references_become_annotations() {
    let reference = json!({
        "type": "web",
        "id": "ref-1",
        "activitySource": 0,
        "url": "https://example.com",
        "title": "Example",
    });
    let found = read_answer(answer(json!([text("answer")]), json!([reference]))).await;
    let annotations = found[0].contents[0].annotations.as_ref().unwrap();
    assert_eq!(annotations.len(), 1);
    assert_eq!(annotations[0].text("type"), Some("citation"));
    assert_eq!(annotations[0].url(), Some("https://example.com"));
    assert_eq!(annotations[0].title(), Some("Example"));
}

#[tokio::test]
async fn test_multiple_messages_with_references() {
    let found = read_answer(json!({
        "response": [
            { "role": "user", "content": [text("q")] },
            { "role": "assistant", "content": [text("part1"), text("part2")] },
        ],
        "references": [{ "type": "searchIndex", "id": "doc-1", "activitySource": 0 }],
    }));
    let found = found.await;
    assert_eq!(found.len(), 2);
    let contents: Vec<_> = found.iter().flat_map(|it| &it.contents).collect();
    assert_eq!(contents.len(), 3);
    for content in contents {
        assert_eq!(content.annotations.as_ref().unwrap().len(), 1);
    }
}
