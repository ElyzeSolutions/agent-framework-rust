//! Hostile and long texts, and the pause between two changes of a message.

use std::time::Duration;

use agent_framework_core::AgentStream;
use agent_framework_core::types::{AgentResponse, Content};
use agent_framework_hosting_telegram::{
    StreamedMessage, TELEGRAM_MAX_TEXT_LENGTH, TelegramFile, telegram_command,
    telegram_from_streaming_run, telegram_media_file, telegram_to_run,
};
use agent_framework_testkit::agent_update;
use futures_util::{StreamExt as _, stream};
use serde_json::json;

/// The texts of the message, when the model sends one of these every 100 ms.
async fn shown(texts: Vec<String>, message: StreamedMessage) -> Vec<String> {
    let updates = stream::iter(texts).then(|text| async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        Ok(agent_update(None, vec![Content::text(text)]))
    });
    let answer = AgentStream::from_updates(updates, AgentResponse::from_updates);
    let operations = telegram_from_streaming_run(answer, message);
    let texts = operations.map(|operation| {
        let text = operation.unwrap().payload["text"].clone();
        text.as_str().unwrap().to_owned()
    });
    texts.collect().await
}

#[tokio::test(start_paused = true)]
async fn changes_have_a_pause_and_the_last_text_always_comes() {
    let mut message = StreamedMessage::new(1, 2);
    message.interval = Some(Duration::from_millis(250));
    let letters = ["a", "b", "c", "d", "e", "f"].map(str::to_owned);
    let texts = shown(letters.to_vec(), message).await;
    assert_eq!(texts, ["a", "abcd", "abcdef"]);
}

/// After the first letter that does not fit, a shorter one must not take its place.
#[tokio::test(start_paused = true)]
async fn a_full_text_does_not_grow() {
    let start = "x".repeat(TELEGRAM_MAX_TEXT_LENGTH - 1);
    let parts = vec![start.clone(), "😀".to_owned(), "y".to_owned()];
    let texts = shown(parts, StreamedMessage::new(1, 2)).await;
    assert_eq!(texts, [start]);
}

#[test]
fn a_command_keeps_what_is_not_the_name_of_a_bot() {
    let command = |text: &str| telegram_command(&json!({"message": {"text": text}}), None);
    assert_eq!(command("/a\nb \n").as_deref(), Some("/a\nb"));
    assert_eq!(command("/a@ b").as_deref(), Some("/a@ b"));
    for text in ["/", "/ a", "/é", " /a", "a /b"] {
        assert_eq!(command(text), None, "{text}");
    }
}

/// The app of the sender writes the type of a document, and the type goes into the address of the file.
#[test]
fn a_media_type_that_is_none_counts_as_absent() {
    let read = |named: &str| {
        let message = json!({"document": {"file_id": "d", "mime_type": named}});
        telegram_media_file(&message).unwrap().media_type
    };
    assert_eq!(read("text/plain; charset=utf-8"), "text/plain");
    assert_eq!(read("image/svg+xml"), "image/svg+xml");
    let long = format!("a/{}", "b".repeat(200));
    for named in [
        "",
        "text",
        "a/b,c",
        "image/png base64,AAAA",
        "a/",
        long.as_str(),
    ] {
        assert_eq!(read(named), "application/octet-stream", "{named}");
    }
}

#[tokio::test]
async fn an_address_without_a_token_is_good() {
    let digits = "1".repeat(40);
    let addresses = [
        format!("https://example.com:8443/{digits}"),
        format!("https://example.com/abc123:{digits}"),
        format!("https://example.com/%25%2525{digits}"),
        "https://example.com/bot123:short".to_owned(),
    ];
    let update = json!({"message": {"document": {"file_id": "d"}}});
    for address in addresses {
        let given = address.clone();
        let files = move |_: TelegramFile| {
            let given = given.clone();
            async move { Ok(Some(given)) }
        };
        let run = telegram_to_run(&update, Some(&files)).await.unwrap();
        assert_eq!(run.input[0].contents[0].as_media().unwrap().uri, address);
    }
}
