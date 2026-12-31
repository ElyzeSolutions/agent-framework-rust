//! Calls of the Bot API, its errors, and the token.

use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::Secret;
use agent_framework_core::types::ErrorKind;
use agent_framework_hosting_telegram::{
    ResolveFileUrl as _, TelegramBot, TelegramFile, TelegramOperation, TelegramRefusal,
    telegram_to_run,
};
use agent_framework_testkit::{FakeTransport, HttpReply};
use agent_framework_transport::{HttpTransport, TransportErrorKind};
use http::StatusCode;
use serde_json::{Value, json};
use tokio::time::Instant;

use crate::site::{BOT, good, refuses, telegram};

fn bot(methods: &FakeTransport, files: &FakeTransport) -> TelegramBot {
    let (methods, files) = (Arc::new(methods.clone()), Arc::new(files.clone()));
    TelegramBot::with_transports(BOT, methods, files)
}

fn call(method: &'static str) -> TelegramOperation {
    let Value::Object(payload) = json!({"chat_id": 1, "text": "hi"}) else {
        unreachable!();
    };
    TelegramOperation { method, payload }
}

#[test]
fn the_token_gives_the_id_and_is_never_shown() {
    let secret = "AAH-abc_def".repeat(3);
    let bot = TelegramBot::new(&Secret::new(format!("123456:{secret}"))).unwrap();
    assert_eq!(bot.id(), 123_456);
    assert!(!format!("{bot:?}").contains(&secret));
    let wrong = [
        secret.clone(),
        format!(":{secret}"),
        "123456:".to_owned(),
        format!("bot123456:{secret}"),
        format!("123456:{secret}/../x"),
        format!("123456:{secret}?x=1"),
        format!("123456:{secret}\n"),
        format!("99999999999999999999:{secret}"),
    ];
    for token in wrong {
        let error = TelegramBot::new(&Secret::new(token)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(!format!("{error:?}").contains("AAH"), "{error:?}");
    }
}

#[tokio::test]
async fn a_refusal_has_its_reason_and_no_token() {
    let secret = "x".repeat(35);
    let leak = format!("POST /bot123:{secret}/sendMessage is not found");
    let methods = FakeTransport::new()
        .reply(refuses(400, "Bad Request: chat not found", None))
        .reply(refuses(404, &leak, None))
        .reply(HttpReply::status(StatusCode::BAD_GATEWAY, leak.clone()))
        .reply(HttpReply::status(StatusCode::OK, "<html>"));
    let bot = bot(&methods, &FakeTransport::new());
    let call = call("sendMessage");

    let error = bot.call(&call).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidRequest);
    let refusal = error.downcast_ref::<TelegramRefusal>().unwrap();
    assert_eq!(refusal.code, 400);
    assert_eq!(refusal.description, "Bad Request: chat not found");
    for code in [404, 502] {
        let error = bot.call(&call).await.unwrap_err();
        let refusal = error.downcast_ref::<TelegramRefusal>().unwrap();
        assert_eq!(refusal.code, code);
        assert!(!format!("{error:?}").contains(&secret));
    }
    let error = bot.call(&call).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
}

#[tokio::test(start_paused = true)]
async fn a_call_waits_only_for_a_short_pause() {
    let methods = FakeTransport::new()
        .reply(refuses(429, "Too Many Requests", Some(3)))
        .reply(refuses(429, "Too Many Requests", Some(4)))
        .reply(good())
        .reply(refuses(429, "Too Many Requests", Some(3600)))
        .reply(HttpReply::Fail(TransportErrorKind::Interrupted));
    let bot = bot(&methods, &FakeTransport::new());
    let start = Instant::now();
    bot.call(&call("sendMessage")).await.unwrap();
    assert_eq!(start.elapsed().as_secs(), 7);

    let error = bot.call(&call("sendMessage")).await.unwrap_err();
    let refusal = error.downcast_ref::<TelegramRefusal>().unwrap();
    assert_eq!(refusal.retry_after, Some(Duration::from_hours(1)));
    // Telegram can have sent the message.
    bot.call(&call("sendMessage")).await.unwrap_err();
    assert_eq!(start.elapsed().as_secs(), 7);
    assert_eq!(methods.sent().len(), 5);
}

#[tokio::test]
async fn a_change_that_changes_nothing_is_no_error() {
    let same = "Bad Request: message is not modified: specified new message content is the same";
    let methods = FakeTransport::new().otherwise(refuses(400, same, None));
    let bot = bot(&methods, &FakeTransport::new());
    bot.call(&call("editMessageText")).await.unwrap();
    bot.call(&call("sendMessage")).await.unwrap_err();
}

fn file(path: &str, size: Option<u64>) -> FakeTransport {
    let result = json!({"file_id": "f", "file_path": path, "file_size": size});
    FakeTransport::new().otherwise(HttpReply::json(&json!({"ok": true, "result": result})))
}

#[tokio::test]
async fn a_file_arrives_inside_of_the_message() {
    let methods = file("photos/file 1.jpg", Some(3));
    let files = FakeTransport::new().otherwise(HttpReply::status(StatusCode::OK, "abc"));
    let bot = bot(&methods, &files);
    let update = json!({"message": {"photo": [{"file_id": "p"}]}});
    let run = telegram_to_run(&update, Some(&bot)).await.unwrap();
    let media = run.input[0].contents[0].as_media().unwrap();
    assert_eq!(media.uri, "data:image/jpeg;base64,YWJj");
    assert_eq!(files.paths(), ["GET photos/file%201.jpg"]);
    assert_eq!(methods.bodies(), [json!({"file_id": "p"})]);
}

#[tokio::test]
async fn a_path_never_leads_away_from_the_files_of_the_bot() {
    let files = FakeTransport::new();
    for path in [
        "",
        "/etc/passwd",
        "../x",
        "a/../../x",
        "a//b",
        "//evil.example/x",
        ".",
    ] {
        let error = bot(&file(path, None), &files).load("f").await.unwrap_err();
        assert_eq!(
            error.kind(),
            ErrorKind::IntegrationInvalidResponse,
            "{path}"
        );
    }
    assert_eq!(files.sent().len(), 0);
    bot(&file("https:evil?x#y", None), &files)
        .load("f")
        .await
        .unwrap();
    assert_eq!(files.paths(), ["GET https%3Aevil%3Fx%23y"]);
}

#[tokio::test]
async fn a_large_file_does_not_load() {
    let files = FakeTransport::new().otherwise(HttpReply::status(StatusCode::OK, "12345"));
    let small = |methods: &FakeTransport| bot(methods, &files).with_longest_file(4);
    let load = async |methods| small(&methods).load("f").await.unwrap();
    // Telegram says the size.
    assert_eq!(load(file("a", Some(5))).await, None);
    assert_eq!(files.sent().len(), 0);
    // Telegram says nothing, or too little.
    assert_eq!(load(file("a", None)).await, None);
    assert_eq!(load(file("a", Some(1))).await, None);
    let refused = refuses(400, "Bad Request: file is too big", None);
    assert_eq!(load(FakeTransport::new().otherwise(refused)).await, None);
    let bot = bot(&file("a", None), &files).with_longest_file(5);
    assert_eq!(bot.load("f").await.unwrap().unwrap(), "12345");
    let large = TelegramFile {
        file_id: "f".to_owned(),
        media_type: "a/b".to_owned(),
    };
    let bot = small(&file("a", None));
    assert_eq!(bot.resolve(large).await.unwrap(), None);
}

#[tokio::test]
async fn the_name_is_asked_one_time() {
    let methods = telegram();
    let bot = bot(&methods, &FakeTransport::new());
    assert_eq!(bot.username().await.unwrap(), "my_bot");
    assert_eq!(bot.clone().username().await.unwrap(), "my_bot");
    assert_eq!(methods.paths(), ["POST getMe"]);
}

#[tokio::test]
async fn a_broken_connection_does_not_show_the_address() {
    let secret = "x".repeat(35);
    // Nothing listens at this port of this computer.
    let address = format!("http://127.0.0.1:1/bot123:{secret}");
    let transport = Arc::new(HttpTransport::new(&address).unwrap());
    let bot = TelegramBot::with_transports(123, Arc::<HttpTransport>::clone(&transport), transport);
    let error = bot.call(&call("sendMessage")).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    let mut shown = format!("{error:?}");
    let mut cause = std::error::Error::source(&error);
    while let Some(error) = cause {
        write!(shown, "{error} {error:?}").unwrap();
        cause = error.source();
    }
    assert!(!shown.contains(&secret), "{shown}");
}
