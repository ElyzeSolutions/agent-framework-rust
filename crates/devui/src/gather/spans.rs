//! Turns the spans of `OTLP` into events for the screen.

use agent_framework_core::types::JsonMap;
use serde_json::{Value, json};

use crate::json::Json as _;

fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    value.at(name).as_array().map_or(&[], Vec::as_slice)
}

/// All spans of an answer, in their order.
#[must_use]
pub fn events_of(data: &Value, response_id: &str, entity_id: &str) -> Vec<Value> {
    let resources = list(data, "resourceSpans").iter();
    let scopes = resources.flat_map(|resource| list(resource, "scopeSpans"));
    let spans = scopes.flat_map(|scope| list(scope, "spans"));
    let spans = spans.filter_map(|span| event_of(span, response_id, entity_id));
    spans.collect()
}

fn text<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
    value.at(name).as_str().filter(|text| !text.is_empty())
}

/// The time in seconds. It comes as a text, because it is too long for some readers.
fn seconds(value: &Value, name: &str) -> Option<f64> {
    let time = match value.at(name) {
        Value::String(text) => text.trim().parse::<i128>().ok()?,
        number => i128::from(number.as_i64()?),
    };
    #[expect(
        clippy::cast_precision_loss,
        reason = "the screen shows milliseconds, and a double has more than that"
    )]
    let time = time as f64 / 1e9;
    Some(time)
}

fn event_of(span: &Value, response_id: &str, entity_id: &str) -> Option<Value> {
    let needed = |name| span.at(name).as_str();
    let (trace_id, span_id) = (needed("traceId")?, needed("spanId")?);
    let name = needed("name")?;
    let began = seconds(span, "startTimeUnixNano");
    let ended = seconds(span, "endTimeUnixNano");
    let duration = began
        .zip(ended)
        .map(|(began, ended)| (ended - began) * 1000.0);
    let status = span.at("status");
    let (status, error) = match status.at("code").as_i64() {
        Some(1) => ("OK", None),
        Some(2) => {
            let error = text(status, "message").unwrap_or("Unknown error");
            ("ERROR", Some(error))
        }
        _ => ("StatusCode.UNSET", None),
    };
    let mut data = json!({
        "type": "trace_span",
        "span_id": span_id,
        "trace_id": trace_id,
        "parent_span_id": text(span, "parentSpanId"),
        "operation_name": name,
        "start_time": began,
        "end_time": ended,
        "duration_ms": duration,
        "attributes": attributes(span),
        "status": status,
        "response_id": response_id,
        "entity_id": entity_id,
    });
    if let Some(error) = error {
        data.set("error", error.into());
    }
    if span.at("events").is_array() {
        let events = list(span, "events").iter().map(|event| {
            json!({
                "name": text(event, "name"),
                "timestamp": seconds(event, "timeUnixNano"),
                "attributes": attributes(event),
            })
        });
        data.set("events", events.collect());
    }
    Some(json!({ "type": "response.trace.completed", "data": data, "sequence_number": 0 }))
}

fn attributes(holder: &Value) -> JsonMap {
    let rows = list(holder, "attributes").iter().filter_map(|row| {
        let value = Some(row.at("value")).filter(|value| value.is_object())?;
        Some((row.at("key").as_str()?.to_owned(), plain(value)))
    });
    rows.collect()
}

/// The value without the name of its type. A list and an object keep their form.
fn plain(value: &Value) -> Value {
    let whole = value.at("intValue");
    let whole = whole
        .as_i64()
        .or_else(|| whole.as_str().and_then(|text| text.trim().parse().ok()));
    if let Some(text) = value.at("stringValue").as_str() {
        text.into()
    } else if let Some(is_true) = value.at("boolValue").as_bool() {
        is_true.into()
    } else if let Some(whole) = whole {
        whole.into()
    } else if let Some(number) = value.at("doubleValue").as_f64() {
        number.into()
    } else {
        value.clone()
    }
}
