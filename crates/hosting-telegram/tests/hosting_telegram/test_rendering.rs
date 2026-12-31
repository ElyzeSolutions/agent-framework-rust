use agent_framework_core::types::{AgentResponse, Content, JsonMap, Message, Role};
use agent_framework_hosting_telegram::{
    StreamedMessage, TELEGRAM_MAX_CAPTION_LENGTH, TELEGRAM_MAX_TEXT_LENGTH, TelegramOperation,
    telegram_from_run, telegram_from_streaming_run,
};
use serde_json::{Value, json};

mod test_telegram_from_streaming_run;

fn image(address: &str) -> Content {
    Content::uri(address, Some("image/png")).unwrap()
}

fn cat() -> Content {
    image("https://example.com/cat.png")
}

fn payload(json: Value) -> JsonMap {
    match json {
        Value::Object(fields) => fields,
        other => panic!("{other} is no object"),
    }
}

mod test_telegram_from_run {
    use super::*;

    fn render(contents: Vec<Content>, parse_mode: Option<&str>) -> TelegramOperation {
        let response = AgentResponse::new(vec![Message::new(Role::ASSISTANT, contents)]);
        telegram_from_run(&response, 555, parse_mode)
    }

    #[test]
    fn test_text_response_renders_send_message() {
        let operation = render(vec![Content::text("hello there")], None);
        assert_eq!(operation.method, "sendMessage");
        let expected = json!({"chat_id": 555, "text": "hello there"});
        assert_eq!(operation.payload, payload(expected));
    }

    #[test]
    fn test_parse_mode_is_included_when_given() {
        let operation = render(vec![Content::text("hi")], Some("MarkdownV2"));
        assert_eq!(operation.payload["parse_mode"], "MarkdownV2");
    }

    #[test]
    fn test_no_text_or_image_falls_back_to_no_response() {
        let operation = render(vec![], None);
        assert_eq!(operation.method, "sendMessage");
        assert_eq!(operation.payload["text"], "(no response)");
    }

    #[test]
    fn test_text_is_truncated_to_max_length() {
        let long = "x".repeat(TELEGRAM_MAX_TEXT_LENGTH + 500);
        let operation = render(vec![Content::text(long)], None);
        let expected = "x".repeat(TELEGRAM_MAX_TEXT_LENGTH);
        assert_eq!(operation.payload["text"], expected);
    }

    #[test]
    fn test_text_is_truncated_by_utf16_code_units() {
        let long = "😀".repeat(TELEGRAM_MAX_TEXT_LENGTH / 2 + 1);
        let operation = render(vec![Content::text(long)], None);
        let expected = "😀".repeat(TELEGRAM_MAX_TEXT_LENGTH / 2);
        assert_eq!(operation.payload["text"], expected);
    }

    #[test]
    fn test_image_uri_renders_send_photo() {
        let operation = render(vec![cat()], None);
        assert_eq!(operation.method, "sendPhoto");
        let expected = json!({"chat_id": 555, "photo": "https://example.com/cat.png"});
        assert_eq!(operation.payload, payload(expected));
    }

    #[test]
    fn test_image_with_text_uses_caption() {
        let operation = render(vec![Content::text("a cat"), cat()], Some("HTML"));
        assert_eq!(operation.method, "sendPhoto");
        assert_eq!(operation.payload["caption"], "a cat");
        assert_eq!(operation.payload["parse_mode"], "HTML");
    }

    #[test]
    fn test_image_caption_is_truncated_by_utf16_code_units() {
        let caption = "😀".repeat(TELEGRAM_MAX_CAPTION_LENGTH / 2 + 1);
        let operation = render(vec![Content::text(caption), cat()], None);
        let expected = "😀".repeat(TELEGRAM_MAX_CAPTION_LENGTH / 2);
        assert_eq!(operation.payload["caption"], expected);
    }

    #[test]
    fn test_inline_image_data_is_not_rendered_as_photo() {
        let operation = render(vec![Content::data(b"image", "image/png")], None);
        assert_eq!(operation.method, "sendMessage");
        let expected = json!({"chat_id": 555, "text": "(no response)"});
        assert_eq!(operation.payload, payload(expected));
    }

    #[test]
    fn test_non_image_uri_is_not_rendered_as_photo() {
        let report = Content::uri("https://example.com/report.pdf", Some("application/pdf"));
        let contents = vec![Content::text("here is a pdf"), report.unwrap()];
        let operation = render(contents, None);
        assert_eq!(operation.method, "sendMessage");
        assert_eq!(operation.payload["text"], "here is a pdf");
    }

    #[test]
    fn test_only_first_image_is_rendered() {
        let first = image("https://example.com/first.png");
        let second = image("https://example.com/second.png");
        let operation = render(vec![first, second], None);
        assert_eq!(operation.payload["photo"], "https://example.com/first.png");
    }
}
