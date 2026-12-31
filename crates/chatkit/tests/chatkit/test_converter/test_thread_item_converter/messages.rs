use super::*;

#[tokio::test]
async fn test_to_agent_input_none() {
    assert_eq!(convert(&[]).await, []);
}

#[tokio::test]
async fn test_to_agent_input_with_text() {
    let messages = convert(&[user(vec![text("Hello, how can you help me?")], Vec::new())]).await;
    assert_eq!(messages, [Message::user("Hello, how can you help me?")]);
}

#[tokio::test]
async fn test_to_agent_input_empty_text() {
    assert_eq!(convert(&[user(vec![text("   ")], Vec::new())]).await, []);
}

#[tokio::test]
async fn test_to_agent_input_no_content() {
    assert_eq!(convert(&[user(Vec::new(), Vec::new())]).await, []);
}

#[tokio::test]
async fn test_to_agent_input_multiple_content_parts() {
    let items = [user(vec![text("Hello "), text("world!")], Vec::new())];
    assert_eq!(convert(&items).await, [Message::user("Hello world!")]);
}

#[tokio::test]
async fn test_to_agent_input_keeps_tag_inline_with_text() {
    let content = vec![text("Ask "), john().into(), text(" about the report.")];
    let messages = convert(&[user(content, Vec::new())]).await;
    let expected = "Ask <TAG>Name:John Doe</TAG> about the report.";
    assert_eq!(messages, [Message::user(expected)]);
}

#[tokio::test]
async fn test_to_agent_input_keeps_tag_only_message() {
    let messages = convert(&[user(vec![john().into()], Vec::new())]).await;
    assert_eq!(messages, [Message::user("<TAG>Name:John Doe</TAG>")]);
}

#[tokio::test]
async fn test_to_agent_input_preserves_non_text_tag_position() {
    struct AddressOfTag;

    impl ConvertThreadItems for AddressOfTag {
        fn tag_to_message_content(&self, tag: &UserMessageTag) -> Content {
            let address = format!("https://example.com/users/{}", tag.text);
            Content::uri(address, Some("text/html")).unwrap()
        }
    }

    let content = vec![text("Ask"), john().into(), text("about the report.")];
    let messages = convert_with(&AddressOfTag, &[user(content, Vec::new())]).await;
    assert_eq!(messages.len(), 1);
    let contents = &messages[0].contents;
    let kinds: Vec<_> = contents.iter().map(Content::type_name).collect();
    assert_eq!(kinds, ["text", "uri", "text"]);
    assert_eq!(contents[0].as_text(), Some("Ask"));
    assert_eq!(media(&contents[1]).1, "https://example.com/users/john");
    assert_eq!(contents[2].as_text(), Some("about the report."));
}

#[tokio::test]
async fn test_to_agent_input_with_quoted_text_for_last_message() {
    let message = UserMessageItem {
        content: vec![text("Please summarize this")],
        quoted_text: Some("Important excerpt".to_owned()),
        ..UserMessageItem::default()
    };
    let messages = convert(&[item("msg_quoted", message)]).await;
    let expected = [
        Message::user("The user is referring to this in particular:\nImportant excerpt"),
        Message::user("Please summarize this"),
    ];
    assert_eq!(messages, expected);
}

#[test]
fn test_hidden_context_to_input() {
    let content = json!("This is hidden context information");
    let hidden = item("h1", HiddenContextItem::default());
    let messages = ThreadItemConverter::new().hidden_context_to_input(&hidden, &content);
    let expected = "<HIDDEN_CONTEXT>This is hidden context information</HIDDEN_CONTEXT>";
    assert_eq!(messages, [Message::system(expected)]);
}

#[test]
fn test_tag_to_message_content() {
    let content = ThreadItemConverter::new().tag_to_message_content(&john());
    assert_eq!(content.as_text(), Some("<TAG>Name:John Doe</TAG>"));
}

#[test]
fn test_tag_to_message_content_no_name() {
    let tag = UserMessageTag {
        id: "tag_2".to_owned(),
        text: "jane".to_owned(),
        ..UserMessageTag::default()
    };
    let content = ThreadItemConverter::new().tag_to_message_content(&tag);
    assert_eq!(content.as_text(), Some("<TAG>Name:jane</TAG>"));
}
