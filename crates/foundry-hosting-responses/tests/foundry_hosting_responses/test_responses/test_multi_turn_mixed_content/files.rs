//! Files in the input.

use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use super::{assert_heard, words};
use crate::support::sessions::Sessions;
use crate::support::{Caller, host, parse, says, user};

/// One byte more than a file may have.
const TOO_LARGE: usize = 50 * 1024 * 1024;
const TALK: &str = "conv_11111111111111111111111111111111111111111111111111";

fn file(field: &str, value: &str, name: &str) -> Value {
    let mut file = json!({"type": "input_file", "filename": name});
    file[field] = json!(value);
    file
}

#[tokio::test]
async fn test_text_and_file_input_single_turn() {
    let url = "https://example.com/doc.pdf";
    let expected = json!([
        {"type": "text", "text": "Summarize this document"},
        {"type": "uri", "uri": url},
    ]);
    let parts = json!([
        words("Summarize this document"),
        file("file_url", url, "doc.pdf")
    ]);
    assert_heard(parts, expected).await;
}

#[tokio::test]
async fn test_text_and_file_data_input_single_turn() {
    let data = "data:application/pdf;base64,JVBERi0xLjQ=";
    let expected = json!([
        {"type": "text", "text": "Summarize this document"},
        {"type": "data", "uri": data},
    ]);
    let parts = json!([
        words("Summarize this document"),
        file("file_data", data, "doc.pdf")
    ]);
    assert_heard(parts, expected).await;
}

#[tokio::test]
async fn test_text_mime_file_data_decoded() {
    let data = format!(
        "data:text/plain;base64,{}",
        STANDARD.encode("Hello, world!")
    );
    let expected = json!([{"type": "text", "text": "[File: greeting.txt]\nHello, world!"}]);
    assert_heard(json!([file("file_data", &data, "greeting.txt")]), expected).await;
}

#[tokio::test]
async fn test_text_mime_file_data_invalid_base64_falls_through() {
    let data = "data:text/plain;base64,!!!invalid!!!";
    let expected = json!([{"type": "data", "uri": data}]);
    assert_heard(json!([file("file_data", data, "bad.txt")]), expected).await;
}

#[tokio::test]
async fn test_inline_file_size_limit_is_enforced_before_the_turn_is_stored() {
    let encoded = format!(
        "data:text/plain;base64,{}",
        STANDARD.encode(vec![b'x'; TOO_LARGE])
    );
    let plain = "x".repeat(TOO_LARGE);
    for (data, with_parser) in [(encoded, false), (plain, true)] {
        let agent = says("read");
        let sessions = Sessions::default();
        let host = host(&agent)
            .sessions(Arc::new(sessions.clone()))
            .largest_body(80 * 1024 * 1024);
        let host = if with_parser { parse(host) } else { host };
        let input = [user(json!([file("file_data", &data, "a.txt")]))];
        let body = json!({"input": input, "conversation": TALK});
        let reply = Caller::local(host).send(body).await;
        reply.assert_refused(400, "Each input file must be under 50 MB.");
        assert!(agent.requests().is_empty() && sessions.saved().is_empty());
    }
}
