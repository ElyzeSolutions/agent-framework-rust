use serde_json::{Value, json};

use crate::host::{CORRELATION, Read};
use crate::reader::{ERROR, Reader, check_names, legacy, shared_state, wire_response};

#[tokio::test]
async fn test_first_transient_storage_error_retries_then_returns_legacy_http_200() {
    let reader = Reader::new([Read::Offline, Read::State(legacy("1.1.0", false))]);

    let (status, body) = reader.json().await;

    assert_eq!(status, 200);
    check_names(&body);
    assert_eq!(body["response"], "Legacy transcript answer");
    assert_eq!(body["status"], "success");
    assert_eq!(body["messageCount"], 1);
    assert_eq!(reader.0.reads(), 2);
}

#[tokio::test]
async fn test_deterministic_shared_read_error_is_terminal_without_retrying_a_later_good_state() {
    let good = || shared_state("succeeded", wire_response("Readable answer"));
    let mut without_results = good();
    let data = without_results["data"].as_object_mut().unwrap();
    data.remove("terminalResults");
    let mut conflict = good();
    conflict["data"]["terminalResults"][CORRELATION]["response"]["extensionData"]["durable_status"] =
        "error".into();

    for bad in [
        Read::State(without_results),
        Read::Text("{not JSON"),
        Read::State(conflict),
    ] {
        let reader = Reader::new([bad, Read::State(good())]);

        let (status, body) = reader.json().await;

        assert_eq!(status, 500);
        assert_eq!(body["status"], "error");
        assert_eq!(body["errorCode"], "state_read_error");
        assert_eq!(body["response"], Value::Null);
        assert_eq!(reader.0.reads(), 1);
    }
}

#[tokio::test]
async fn test_http_500_fills_only_missing_or_blank_failed_content_diagnostics() {
    let cases = [
        json!({}),
        json!({"errorCode": ""}),
        json!({"message": ""}),
        json!({"errorCode": "", "message": ""}),
        json!({"errorCode": "ProviderSpecific"}),
        json!({"message": "Provider diagnostic"}),
        json!({"errorCode": "ProviderSpecific", "message": ""}),
        json!({"errorCode": "", "message": "Provider diagnostic"}),
        json!({"errorCode": "  ", "message": "  "}),
        json!({"errorCode": "  ProviderSpecific  ", "message": "  Provider diagnostic  "}),
    ];
    for fields in cases {
        let expected = |name: &str, other: &str| {
            let text = fields.get(name).and_then(Value::as_str).unwrap_or_default();
            let text = if text.trim().is_empty() { other } else { text };
            text.to_owned()
        };
        let (code, message) = (
            expected("errorCode", "schema_error"),
            expected("message", ERROR),
        );
        let mut error = fields.clone();
        error["$type"] = "error".into();
        let mut stored = wire_response("Partial answer, not the failure diagnostic");
        let contents = stored["messages"][0]["contents"].as_array_mut().unwrap();
        contents.push(error);

        let (status, body) = Reader::of(shared_state("failed", stored)).json().await;

        assert_eq!(status, 500);
        assert_eq!(body["status"], "error");
        assert_eq!(body["response"], Value::Null);
        assert_eq!(body["errorCode"], code, "{fields}");
        assert_eq!(body["error"], message, "{fields}");
        let messages = body["agentResponse"]["messages"].as_array().unwrap();
        let errors: Vec<_> = messages
            .iter()
            .flat_map(|message| message["contents"].as_array().unwrap())
            .filter(|content| content["type"] == "error")
            .collect();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0]["error_code"], code);
        assert_eq!(errors[0]["message"], message);
    }
}
