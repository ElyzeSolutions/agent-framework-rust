//! The spans of the dashboard as events of the screen.

use agent_framework_devui::gather::events_of;
use serde_json::{Value, json};

/// The data of the only event for these spans.
fn data(spans: &Value) -> Value {
    let events = events(spans);
    assert_eq!(events.len(), 1);
    events[0]["data"].clone()
}

fn events(spans: &Value) -> Vec<Value> {
    let trace = json!({ "resourceSpans": [{ "scopeSpans": [{ "spans": spans }] }] });
    events_of(&trace, "resp_123", "writer-service/writer")
}

#[test]
fn convert_to_trace_events_otlp_span_preserves_hierarchy_timing_attributes_and_error() {
    let events = events(&json!([{
        "traceId": "00112233445566778899aabbccddeeff",
        "spanId": "0011223344556677",
        "parentSpanId": "8899aabbccddeeff",
        "name": "invoke_agent",
        "startTimeUnixNano": "1000000000",
        "endTimeUnixNano": "2500000000",
        "attributes": [
            { "key": "gen_ai.usage.input_tokens", "value": { "intValue": "12" } },
            { "key": "agent.name", "value": { "stringValue": "writer" } },
            { "key": "cached", "value": { "boolValue": true } },
        ],
        "status": { "code": 2, "message": "model failed" },
        "events": [{
            "name": "exception",
            "timeUnixNano": "2000000000",
            "attributes": [{ "key": "exception.type", "value": { "stringValue": "System.Exception" } }],
        }],
    }]));
    assert_eq!(
        events,
        [json!({
            "type": "response.trace.completed",
            "sequence_number": 0,
            "data": {
                "type": "trace_span",
                "trace_id": "00112233445566778899aabbccddeeff",
                "span_id": "0011223344556677",
                "parent_span_id": "8899aabbccddeeff",
                "operation_name": "invoke_agent",
                "start_time": 1.0,
                "end_time": 2.5,
                "duration_ms": 1500.0,
                "attributes": { "gen_ai.usage.input_tokens": 12, "agent.name": "writer", "cached": true },
                "status": "ERROR",
                "error": "model failed",
                "response_id": "resp_123",
                "entity_id": "writer-service/writer",
                "events": [{
                    "name": "exception",
                    "timestamp": 2.0,
                    "attributes": { "exception.type": "System.Exception" },
                }],
            },
        })]
    );
}

#[test]
fn convert_to_trace_events_unset_statuses_use_frontend_contract_value() {
    let events = events(&json!([
        { "traceId": "trace", "spanId": "one", "name": "invoke_agent" },
        { "traceId": "trace", "spanId": "two", "name": "invoke_tool", "status": { "code": 0 } },
    ]));
    assert_eq!(events.len(), 2);
    for event in events {
        assert_eq!(event["data"]["status"], "StatusCode.UNSET");
    }
}

#[test]
fn convert_to_trace_events_mixed_span_entries_preserves_numeric_and_structured_attributes() {
    let labels = json!({ "arrayValue": { "values": [{ "stringValue": "draft" }] } });
    let trace = json!({ "resourceSpans": [
        { "resource": {} },
        { "scopeSpans": [
            { "scope": { "name": "empty" } },
            { "spans": [
                { "traceId": "trace", "name": "missing_span_id" },
                {
                    "traceId": "trace", "spanId": "span", "name": "invoke_agent",
                    "startTimeUnixNano": 1_000_000_000, "endTimeUnixNano": 1_250_000_000,
                    "status": { "code": 1 },
                    "attributes": [
                        { "key": "count", "value": { "intValue": 42 } },
                        { "key": "score", "value": { "doubleValue": 0.75 } },
                        { "key": "labels", "value": labels },
                    ],
                },
            ] },
        ] },
    ] });
    let events = events_of(&trace, "resp_123", "writer");
    assert_eq!(events.len(), 1);
    let data = &events[0]["data"];
    assert_eq!(data["status"], "OK");
    assert_eq!(data["duration_ms"], 250.0);
    let expected = json!({ "count": 42, "score": 0.75, "labels": labels });
    assert_eq!(data["attributes"], expected);
}

#[test]
fn convert_to_trace_events_partial_attributes_preserves_complete_entries() {
    let data = data(&json!([{
        "traceId": "trace", "spanId": "span", "name": "invoke_agent", "status": {},
        "attributes": [
            { "value": { "stringValue": "unlabeled" } },
            { "key": "missing" },
            { "key": "not-an-object", "value": null },
            { "key": "large-count", "value": { "intValue": "9223372036854775808" } },
            { "key": "cached", "value": { "boolValue": false } },
        ],
    }]));
    assert_eq!(data["status"], "StatusCode.UNSET");
    let large = json!({ "intValue": "9223372036854775808" });
    let expected = json!({ "large-count": large, "cached": false });
    assert_eq!(data["attributes"], expected);
}

#[test]
fn convert_to_trace_events_error_without_message_reports_fallback() {
    let data = data(&json!([
        { "traceId": "trace", "spanId": "span", "name": "invoke_agent", "status": { "code": 2 } },
    ]));
    assert_eq!(data["status"], "ERROR");
    assert_eq!(data["error"], "Unknown error");
}

#[test]
fn convert_to_trace_events_without_resource_span_array_returns_no_events() {
    for trace in [json!({}), json!({ "resourceSpans": null }), Value::Null] {
        assert_eq!(events_of(&trace, "resp_123", "writer"), Vec::<Value>::new());
    }
}

#[test]
fn convert_to_trace_events_unparseable_timestamp_preserves_span_without_duration() {
    let data = data(&json!([{
        "traceId": "trace", "spanId": "span", "name": "invoke_agent",
        "startTimeUnixNano": "not-a-timestamp", "endTimeUnixNano": 1_250_000_000,
    }]));
    assert_eq!(data["span_id"], "span");
    assert_eq!(data["start_time"], Value::Null);
    assert_eq!(data["end_time"], 1.25);
    assert_eq!(data["duration_ms"], Value::Null);
}
