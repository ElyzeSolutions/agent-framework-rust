use super::*;

use agent_framework_core::types::{Content, ErrorKind, Role};

async fn run(update: &Value) -> RunRequest {
    telegram_to_run(update, None).await.unwrap()
}

async fn fails(update: &Value, text: &str) {
    let error = telegram_to_run(update, None).await.err().unwrap();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains(text), "{error}");
}

/// Gives this address for the photo `p1`.
fn gives(address: Option<&str>) -> impl ResolveFileUrl + use<> {
    let address = address.map(str::to_owned);
    move |file: TelegramFile| {
        assert_eq!(file.file_id, "p1");
        let address = address.clone();
        async move { Ok::<_, Error>(address) }
    }
}

fn cat() -> Value {
    let photo = json!([{"file_id": "p1", "file_size": 10}]);
    message_update(json!({"caption": "a cute cat", "photo": photo}))
}

fn photo_alone() -> Value {
    message_update(json!({"photo": [{"file_id": "p1", "file_size": 10}]}))
}

fn kinds(run: &RunRequest) -> Vec<&str> {
    let contents = run.input[0].contents.iter();
    contents.map(Content::type_name).collect()
}

#[tokio::test]
async fn test_message_text_becomes_user_message() {
    let run = run(&says("hello")).await;
    assert_eq!(run.input.len(), 1);
    assert_eq!(run.input[0].role, Role::USER);
    assert_eq!(run.input[0].text(), "hello");
    assert!(run.session.is_none());
}

#[tokio::test]
async fn test_stream_flag_is_forwarded() {
    // A run is always a stream that can also give the whole answer. The program says in the request how the model sends it.
    let mut run = run(&says("hello")).await;
    assert_eq!(run.delivery, Delivery::Streamed);
    run.delivery = Delivery::Whole;
}

#[tokio::test]
async fn test_edited_message_becomes_user_message() {
    let update = json!({"update_id": 1, "edited_message": {"chat": {"id": 1}, "text": "edited"}});
    assert_eq!(run(&update).await.input[0].text(), "edited");
}

#[tokio::test]
async fn test_callback_query_data_becomes_user_text() {
    let query = json!({"id": "cb1", "data": "action:confirm"});
    let update = json!({"update_id": 1, "callback_query": query});
    assert_eq!(run(&update).await.input[0].text(), "action:confirm");
}

#[tokio::test]
async fn test_caption_used_when_no_text() {
    assert_eq!(run(&cat()).await.input[0].text(), "a cute cat");
}

#[tokio::test]
async fn test_media_resolved_via_resolver() {
    let files = gives(Some("https://example.com/p1.jpg"));
    let run = telegram_to_run(&cat(), Some(&files)).await.unwrap();
    assert_eq!(kinds(&run), ["uri", "text"]);
    let media = run.input[0].contents[0].as_media().unwrap();
    assert_eq!(media.uri, "https://example.com/p1.jpg");
    assert_eq!(media.media_type.as_deref(), Some("image/jpeg"));
    assert_eq!(run.input[0].text(), "a cute cat");
}

#[tokio::test]
async fn test_media_resolver_rejects_bot_token_url() {
    let secret = "x".repeat(35);
    let nested = "https://proxy.example/fetch?u=https";
    let addresses = [
        format!("https://api.telegram.org/file/bot123456:{secret}/photos/p1.jpg"),
        format!("{nested}%3A%2F%2Fapi.telegram.org%2Ffile%2Fbot123456%3A{secret}%2Fp1.jpg"),
        format!("{nested}%253A%252F%252Fapi.telegram.org%252Ffile%252Fbot123456%253A{secret}"),
        format!("https://proxy.example/file?token=123456:{secret}&path=p1.jpg"),
        format!("https://proxy.example/file?token=123456%3A{secret}&path=p1.jpg"),
    ];
    for address in addresses {
        let files = gives(Some(&address));
        let error = telegram_to_run(&cat(), Some(&files)).await.err().unwrap();
        assert!(error.message().contains("bot token"), "{error}");
        assert!(!format!("{error:?} {error}").contains(&secret));
    }
}

#[tokio::test]
async fn test_media_resolver_accepts_data_uri() {
    let files = gives(Some("data:image/jpeg;base64,/9j/4AAQ"));
    let run = telegram_to_run(&photo_alone(), Some(&files)).await.unwrap();
    assert_eq!(kinds(&run), ["data"]);
}

#[tokio::test]
async fn test_media_without_resolver_preserves_text() {
    let run = run(&cat()).await;
    assert_eq!(run.input[0].text(), "a cute cat");
    assert_eq!(kinds(&run), ["text"]);
}

#[tokio::test]
async fn test_media_resolver_returning_none_preserves_text() {
    let files = gives(None);
    let run = telegram_to_run(&cat(), Some(&files)).await.unwrap();
    assert_eq!(run.input[0].text(), "a cute cat");
}

#[tokio::test]
async fn test_media_only_unresolved_raises() {
    fails(&photo_alone(), "Cannot resolve").await;
    let files = gives(None);
    let error = telegram_to_run(&photo_alone(), Some(&files)).await;
    assert!(error.err().unwrap().message().contains("Cannot resolve"));
}

#[tokio::test]
async fn test_media_only_no_resolver_raises() {
    let update = message_update(json!({"document": {"file_id": "d1"}}));
    fails(&update, "Cannot resolve").await;
}

#[tokio::test]
async fn test_empty_message_raises() {
    let update = json!({"update_id": 1, "message": {"chat": {"id": 1}}});
    fails(&update, "no text, caption, or resolvable media").await;
}

#[tokio::test]
async fn test_callback_query_without_data_raises() {
    let update = json!({"update_id": 1, "callback_query": {"id": "cb1"}});
    fails(&update, "no actionable").await;
}

#[tokio::test]
async fn test_update_without_actionable_content_raises() {
    fails(
        &json!({"update_id": 1, "poll": {"id": "p1"}}),
        "no actionable",
    )
    .await;
}
