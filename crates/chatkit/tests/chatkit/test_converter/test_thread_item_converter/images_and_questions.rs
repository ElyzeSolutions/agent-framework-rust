use std::sync::Mutex;

use agent_framework_chatkit::types::{
    ChoiceOption, FreeformInput, MultipleChoiceInput, StructuredInputAnswer, StructuredInputStatus,
};

use super::*;

/// A converter with an answer of its own for questions and images.
struct Custom {
    answer: Result<Vec<Message>>,
    calls: Mutex<Vec<String>>,
}

impl Custom {
    fn new(answer: Result<Vec<Message>>) -> Self {
        let calls = Mutex::default();
        Self { answer, calls }
    }

    fn answer(&self, item: &ThreadItem) -> BoxFuture<'_, Result<Vec<Message>>> {
        self.calls.lock().unwrap().push(item.id.clone());
        Box::pin(std::future::ready(self.answer.clone()))
    }
}

impl ConvertThreadItems for Custom {
    fn structured_input_to_input<'a>(
        &'a self,
        item: &'a ThreadItem,
        _: &'a StructuredInputItem,
    ) -> BoxFuture<'a, Result<Vec<Message>>> {
        self.answer(item)
    }

    fn generated_image_to_input<'a>(
        &'a self,
        item: &'a ThreadItem,
        _: &'a GeneratedImageItem,
    ) -> BoxFuture<'a, Result<Vec<Message>>> {
        self.answer(item)
    }
}

async fn assert_override_counts(kind: impl Into<ItemKind>) {
    let note = |text: &str| HiddenContextItem {
        content: json!(text),
    };
    let items = [
        item("before", note("before")),
        item("changed", kind),
        item("after", note("after")),
    ];
    for expected in [vec![], vec!["redacted"], vec!["first", "second"]] {
        let answer = expected.iter().copied().map(Message::user).collect();
        let converter = Custom::new(Ok(answer));
        let messages = convert_with(&converter, &items).await;
        assert_eq!(*converter.calls.lock().unwrap(), ["changed"]);
        let texts = texts(&messages);
        let [before, middle @ .., after] = texts.as_slice() else {
            panic!("too few messages: {texts:?}");
        };
        assert_eq!(middle, expected);
        assert_eq!(before, "<HIDDEN_CONTEXT>before</HIDDEN_CONTEXT>");
        assert_eq!(after, "<HIDDEN_CONTEXT>after</HIDDEN_CONTEXT>");
    }
}

async fn assert_error_reaches_caller(kind: impl Into<ItemKind>) {
    let items = [item("changed", kind)];
    for (kind, text) in [
        (ErrorKind::InvalidValue, "conversion failed"),
        (ErrorKind::Cancelled, "stopped"),
    ] {
        let converter = Custom::new(Err(Error::new(kind, text)));
        let error = ConvertThreadItems::to_agent_input(&converter, &items).await;
        let error = error.unwrap_err();
        assert_eq!((error.kind(), error.to_string()), (kind, text.to_owned()));
    }
}

#[tokio::test]
async fn test_to_agent_input_with_structured_input() {
    let choice = |value: &str| ChoiceOption {
        value: value.to_owned(),
    };
    let priority = MultipleChoiceInput {
        id: "priority".to_owned(),
        question: "What priority should I use?".to_owned(),
        options: vec![choice("High"), choice("Urgent")],
        multiple: true,
        answer: Some(StructuredInputAnswer {
            values: vec!["High".to_owned(), "Urgent".to_owned()],
            skipped: false,
        }),
    };
    let notes = FreeformInput {
        id: "notes".to_owned(),
        question: "Any extra context?".to_owned(),
        answer: Some(StructuredInputAnswer {
            values: Vec::new(),
            skipped: true,
        }),
        description: None,
    };
    let owner = FreeformInput {
        id: "owner".to_owned(),
        question: "Who owns this?".to_owned(),
        ..FreeformInput::default()
    };
    for (status, name) in [
        (StructuredInputStatus::Pending, "pending"),
        (StructuredInputStatus::Answered, "answered"),
        (StructuredInputStatus::Skipped, "skipped"),
    ] {
        let inputs = vec![
            priority.clone().into(),
            notes.clone().into(),
            owner.clone().into(),
        ];
        let input = StructuredInputItem { status, inputs };
        let messages = convert(&[item("structured_1", input)]).await;
        let expected = format!(
            "A structured input request was displayed to the user with the following status: {name}\n\
             <StructuredInput>\n\
             - What priority should I use?: High, Urgent\n\
             - Any extra context?: skipped\n\
             - Who owns this?: unanswered\n\
             </StructuredInput>"
        );
        assert_eq!(messages, [Message::user(expected)]);
    }
}

#[tokio::test]
async fn test_to_agent_input_uses_structured_input_override() {
    assert_override_counts(StructuredInputItem::default()).await;
}

#[tokio::test]
async fn test_to_agent_input_propagates_structured_input_override_errors() {
    assert_error_reaches_caller(StructuredInputItem::default()).await;
}

#[tokio::test]
async fn test_to_agent_input_with_generated_image() {
    for url in [
        "https://example.com/image.png",
        "https://example.com/asset?signature=sample",
    ] {
        let messages = convert(&[item("generated_1", image(url))]).await;
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].role, Role::USER);
        let contents = &messages[0].contents;
        assert_eq!(contents.len(), 2);
        let expected = "The following image was generated by the agent.";
        assert_eq!(contents[0].as_text(), Some(expected));
        assert_eq!(media(&contents[1]), ("uri", url, Some("image/*")));
    }
}

#[tokio::test]
async fn test_to_agent_input_preserves_generated_image_data_uri_media_type() {
    for media_type in ["image/png", "image/jpeg", "image/webp"] {
        let uri = format!("data:{media_type};base64,YQ==");
        let messages = convert(&[item("generated_1", image(&uri))]).await;
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].role, Role::USER);
        let contents = &messages[0].contents;
        assert_eq!(contents.len(), 2);
        assert_eq!(contents[0].type_name(), "text");
        assert_eq!(
            media(&contents[1]),
            ("data", uri.as_str(), Some(media_type))
        );
    }
}

#[tokio::test]
async fn test_generated_image_to_input_without_image_returns_none() {
    let unfinished = GeneratedImageItem::default();
    let place = item("generated_1", unfinished.clone());
    let converter = ThreadItemConverter::new();
    let messages = converter
        .generated_image_to_input(&place, &unfinished)
        .await;
    assert_eq!(messages.unwrap(), []);
    assert_eq!(convert(&[place]).await, []);
}

#[tokio::test]
async fn test_to_agent_input_uses_generated_image_override() {
    assert_override_counts(image("https://example.com/image.png")).await;
}

#[tokio::test]
async fn test_to_agent_input_propagates_generated_image_override_errors() {
    assert_error_reaches_caller(image("https://example.com/image.png")).await;
}
