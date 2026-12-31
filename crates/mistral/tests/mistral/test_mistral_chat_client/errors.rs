use agent_framework_core::ChatOptions;
use agent_framework_core::types::ErrorKind;
use agent_framework_transport::TransportErrorKind;
use http::StatusCode;
use serde_json::json;

use crate::service::{Answer, Server, ask, client_of, event, hello, updates, whole_answer};

fn refusal(status: StatusCode, message: &str) -> Server {
    let body = json!({"message": message}).to_string();
    Server::new([Answer::Body(status, body)])
}

#[test]
fn test_get_response_http_error_wrapped() {
    for (status, kind) in [
        (StatusCode::UNAUTHORIZED, ErrorKind::ChatClientInvalidAuth),
        (StatusCode::BAD_REQUEST, ErrorKind::ChatClientInvalidRequest),
        (StatusCode::INTERNAL_SERVER_ERROR, ErrorKind::ChatClient),
    ] {
        let server = refusal(status, "request failed");
        let error = ask(&server, ChatOptions::default()).unwrap_err();
        assert_eq!(error.kind(), kind);
        let expected = format!("status {}: request failed", status.as_u16());
        assert!(error.message().contains(&expected));
    }
}

#[test]
fn test_get_response_network_error_wrapped() {
    let server = Server::new([Answer::Lost("offline")]);
    let error = ask(&server, ChatOptions::default()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClient);
    assert!(error.message().contains("Mistral chat request failed"));
}

#[test]
fn test_get_response_invalid_payload_wrapped() {
    for answer in [
        Answer::Body(StatusCode::OK, "{".into()),
        whole_answer(json!([])),
        whole_answer(json!({"choices": ["not-an-object"]})),
    ] {
        let error = ask(&Server::new([answer]), ChatOptions::default()).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidResponse);
        assert!(error.message().contains("response was invalid"));
    }
}

#[test]
fn test_streaming_mid_stream_error_wrapped() {
    let part = format!("data: {}\n\n", event(json!({"content": "partial"}), None));
    let broken = Answer::Parts(vec![part], Some(TransportErrorKind::Interrupted));
    let client = client_of(&Server::new([broken]));
    let (seen, end) = updates(&client, hello(ChatOptions::default()));
    assert_eq!(seen.len(), 1);
    let error = end.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClient);
    assert!(
        error
            .message()
            .contains("Mistral streaming chat request failed")
    );
}

#[test]
fn test_streaming_invalid_event_wrapped() {
    let client = client_of(&Server::new([Answer::Parts(
        vec!["data: {\n\n".into()],
        None,
    )]));
    let error = updates(&client, hello(ChatOptions::default()))
        .1
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidResponse);
    assert!(error.message().contains("response was invalid"));
}

#[test]
fn test_streaming_http_error_wrapped() {
    let client = client_of(&refusal(StatusCode::TOO_MANY_REQUESTS, "rate limited"));
    let error = updates(&client, hello(ChatOptions::default()))
        .1
        .unwrap_err();
    assert!(error.message().contains("status 429"));
}
