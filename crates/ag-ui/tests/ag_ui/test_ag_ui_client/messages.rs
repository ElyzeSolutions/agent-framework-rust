//! What the server gets of the messages, and the state in them.

use super::*;

/// The body of the request with these messages.
async fn sent(messages: &Value, extra: &Value) -> Value {
    let transport = server(&in_events(&[]));
    let question = asks(&client(transport.clone())).messages(messages.clone());
    let question = question.options(with_extra(extra));
    question.ask(Caller::Client).await.unwrap();
    transport.bodies().remove(0)
}

fn carrier(state: &Value) -> Value {
    let content = agent_framework_ag_ui::state_carrier(&object(state));
    json!({"role": "user", "contents": [as_json(content)]})
}

/// A carrier with an address that the program wrote itself.
fn carrier_at(address: &str) -> Value {
    json!({"role": "user", "contents": [{
        "type": "data",
        "uri": address,
        "media_type": "application/json",
        "additional_properties": {agent_framework_ag_ui::STATE_CARRIER: true},
    }]})
}

fn said(role: &str, text: &str) -> Value {
    json!({"role": role, "contents": [text]})
}

fn json_file(json: &str) -> Value {
    data(json, "application/json")
}

fn texts(body: &Value) -> Value {
    each(&body["messages"], "content")
}

mod test_agui_chat_client {
    use super::*;

    #[tokio::test]
    async fn test_extract_state_from_messages_no_state() {
        let messages = json!([said("user", "Hello"), said("assistant", "Hi there")]);
        let body = sent(&messages, &json!({})).await;
        assert_eq!(texts(&body), json!(["Hello", "Hi there"]));
        assert_eq!(body["state"], json!(null));
    }

    #[tokio::test]
    async fn test_extract_state_from_messages_with_state() {
        let state = json!({"key": "value", "count": 42});
        let messages = json!([said("user", "Hello"), carrier(&state)]);
        let body = sent(&messages, &json!({})).await;
        assert_eq!(texts(&body), json!(["Hello"]));
        assert_eq!(body["state"], state);
    }

    #[tokio::test]
    async fn test_extract_state_from_messages_removes_historical_carriers_and_uses_latest_state() {
        let messages = json!([
            said("user", "Initial prompt"),
            carrier(&json!({"version": "old"})),
            said("assistant", "Initial response"),
            carrier(&json!({"version": "new"})),
            said("user", "Follow-up prompt"),
        ]);
        let body = sent(&messages, &json!({})).await;
        assert_eq!(
            texts(&body),
            json!(["Initial prompt", "Initial response", "Follow-up prompt"])
        );
        assert_eq!(body["state"], json!({"version": "new"}));
    }

    #[tokio::test]
    async fn test_explicit_final_carrier_wins_over_legacy_fallback() {
        let file = json!({"role": "user", "contents": [json_file(r#"{"document":"keep"}"#)]});
        let messages = json!([file, carrier(&json!({"source": "explicit"}))]);
        let body = sent(&messages, &json!({"allow_legacy_state_carrier": true})).await;
        assert_eq!(len(&body["messages"]), 1);
        assert_eq!(body["messages"][0]["content"][0]["type"], "document");
        assert_eq!(body["state"], json!({"source": "explicit"}));
    }

    #[tokio::test]
    async fn test_extract_state_from_messages_with_parameterized_data_uri() {
        let state = json!({"key": "value", "count": 42});
        let encoded = BASE64.encode(state.to_string());
        let address = format!("data:application/json;charset=utf-8;base64,{encoded}");
        let messages = json!([said("user", "Hello"), carrier_at(&address)]);
        let body = sent(&messages, &json!({})).await;
        assert_eq!(texts(&body), json!(["Hello"]));
        assert_eq!(body["state"], state);
    }

    #[tokio::test]
    async fn test_extract_state_invalid_json() {
        let encoded = BASE64.encode("not valid json");
        let address = format!("data:application/json;base64,{encoded}");
        let body = sent(&json!([carrier_at(&address)]), &json!({})).await;
        assert_eq!(body["messages"], json!([]));
        assert_eq!(body["state"], json!(null));
    }

    #[tokio::test]
    async fn test_extract_state_invalid_base64() {
        let address = "data:application/json;base64,not-valid-base64!";
        let body = sent(&json!([carrier_at(address)]), &json!({})).await;
        assert_eq!(body["messages"], json!([]));
        assert_eq!(body["state"], json!(null));
    }

    #[tokio::test]
    async fn test_extract_state_from_empty_messages() {
        let body = sent(&json!([]), &json!({})).await;
        assert_eq!(body["messages"], json!([]));
        assert_eq!(body["state"], json!(null));
    }

    #[tokio::test]
    async fn test_convert_messages_to_agui_format() {
        let mut answer = said("assistant", "Let me check.");
        answer["message_id"] = json!("msg_123");
        let messages = json!([said("user", "What is the weather?"), answer]);
        let written = write(&messages);
        assert_eq!(len(&written), 2);
        assert_eq!(written[0]["role"], "user");
        assert_eq!(written[0]["content"], "What is the weather?");
        assert_eq!(
            written[1],
            json!({"role": "assistant", "content": "Let me check.", "id": "msg_123"})
        );
        assert_eq!(sent(&messages, &json!({})).await["messages"][1], written[1]);
    }

    #[tokio::test]
    async fn test_sends_multimodal_messages_in_request() {
        let message = json!({
            "role": "user",
            "contents": [
                "describe this",
                uri("https://example.com/cat.png", Some("image/png")),
                data("abc", "image/png"),
            ],
            "message_id": "msg-request",
        });
        let body = sent(&json!([message]), &json!({})).await;
        let address =
            json!({"type": "url", "value": "https://example.com/cat.png", "mimeType": "image/png"});
        let bytes = json!({"type": "data", "value": "YWJj", "mimeType": "image/png"});
        assert_eq!(
            body["messages"],
            json!([{
                "id": "msg-request",
                "role": "user",
                "content": [
                    {"type": "text", "text": "describe this"},
                    {"type": "image", "source": address},
                    {"type": "image", "source": bytes},
                ],
            }])
        );
    }

    fn document() -> Value {
        let value = "eyJkb2N1bWVudCI6ImtlZXAgbWUifQ==";
        let source = json!({"type": "data", "value": value, "mimeType": "application/json"});
        json!({"type": "document", "source": source})
    }

    #[tokio::test]
    async fn test_sends_mixed_json_attachment_when_legacy_compatibility_is_enabled() {
        let prompt = "summarize the attached JSON document";
        let message = json!({
            "role": "user",
            "contents": [prompt, json_file(r#"{"document":"keep me"}"#)],
            "message_id": "msg-json-document",
        });
        let body = sent(
            &json!([message]),
            &json!({"allow_legacy_state_carrier": true}),
        )
        .await;
        assert_eq!(body["state"], json!(null));
        assert_eq!(
            body["messages"],
            json!([{
                "id": "msg-json-document",
                "role": "user",
                "content": [{"type": "text", "text": prompt}, document()],
            }])
        );
    }

    #[tokio::test]
    async fn test_sends_json_attachment_without_state_carrier_in_request() {
        let message = json!({
            "role": "user",
            "contents": [json_file(r#"{"document":"keep me"}"#)],
            "message_id": "msg-json-only-document",
        });
        let body = sent(&json!([message]), &json!({})).await;
        assert_eq!(body["state"], json!(null));
        assert_eq!(
            body["messages"],
            json!([{"id": "msg-json-only-document", "role": "user", "content": [document()]}])
        );
    }

    #[tokio::test]
    async fn test_sends_legacy_json_state_with_compatibility_option() {
        let logs = agent_framework_testkit::Logs::start();
        let message = json!({"role": "user", "contents": [json_file(r#"{"legacy":"keep"}"#)]});
        let body = sent(
            &json!([message]),
            &json!({"allow_legacy_state_carrier": true}),
        )
        .await;
        assert_eq!(body["state"], json!({"legacy": "keep"}));
        assert_eq!(body["messages"], json!([]));
        assert!(
            logs.warnings()
                .iter()
                .any(|line| line.contains("state_carrier"))
        );
    }

    #[tokio::test]
    async fn test_state_transmission() {
        let state = json!({"user_id": "123", "session": "abc"});
        let messages = json!([said("user", "Hello"), carrier(&state)]);
        assert_eq!(sent(&messages, &json!({})).await["state"], state);
    }
}
