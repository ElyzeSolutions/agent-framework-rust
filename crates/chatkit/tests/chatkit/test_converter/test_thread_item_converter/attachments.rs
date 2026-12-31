use super::*;

async fn content_of(converter: &ThreadItemConverter, attachment: &Attachment) -> Option<Content> {
    let item = user(Vec::new(), Vec::new());
    let content = converter.attachment_to_message_content(&item, attachment);
    in_time(content).await.unwrap()
}

#[tokio::test]
async fn test_attachment_to_message_content_file_without_fetcher() {
    assert_eq!(content_of(&ThreadItemConverter::new(), &file()).await, None);
}

#[tokio::test]
async fn test_attachment_to_message_content_image_with_preview_url() {
    let address = "https://example.com/photo.jpg";
    let content = content_of(&ThreadItemConverter::new(), &photo(address)).await;
    let content = content.unwrap();
    assert_eq!(media(&content), ("uri", address, Some("image/jpeg")));
}

#[tokio::test]
async fn test_attachment_to_message_content_with_data_fetcher() {
    let load = |attachment: Attachment| async move {
        assert_eq!(attachment.id(), Some("file_123"));
        Ok(Bytes::from_static(b"file content data"))
    };
    let content = content_of(&ThreadItemConverter::with_loader(load), &file()).await;
    let expected = Content::data(b"file content data", "application/pdf");
    assert_eq!(content, Some(expected));
}

#[tokio::test]
async fn test_attachment_to_message_content_fetcher_failure_falls_back_to_preview_url() {
    let load = |_| async { Err(Error::new(ErrorKind::Storage, "storage unavailable")) };
    let address = "https://example.com/fallback.jpg";
    let content = content_of(&ThreadItemConverter::with_loader(load), &photo(address)).await;
    assert_eq!(media(&content.unwrap()).1, address);
}

#[tokio::test]
async fn test_to_agent_input_with_image_attachment() {
    let address = "https://example.com/photo.jpg";
    let message = user(vec![text("Check out this photo!")], vec![photo(address)]);
    let messages = convert(&[message]).await;
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].role, Role::USER);
    let [said, shown] = messages[0].contents.as_slice() else {
        panic!("not two parts: {messages:?}");
    };
    assert_eq!(said.as_text(), Some("Check out this photo!"));
    assert_eq!(media(shown), ("uri", address, Some("image/jpeg")));
}

#[tokio::test]
async fn test_to_agent_input_with_file_attachment_and_fetcher() {
    let load = |_| async { Ok(Bytes::from_static(b"PDF content data")) };
    let items = [user(vec![text("Here's the document")], vec![file()])];
    let messages = convert_with(&ThreadItemConverter::with_loader(load), &items).await;
    let expected = vec![
        Content::text("Here's the document"),
        Content::data(b"PDF content data", "application/pdf"),
    ];
    assert_eq!(messages, [Message::new(Role::USER, expected)]);
}
