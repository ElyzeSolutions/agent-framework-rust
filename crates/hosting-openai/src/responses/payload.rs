//! What an answer says about itself: its status, its model, its counts.

use agent_framework_core::types::{
    AgentResponse, Error, ErrorKind, FinishReason, JsonMap, Result, UsageDetails,
};
use serde_json::{Value, json};

const STATUSES: [&str; 6] = [
    "completed",
    "failed",
    "in_progress",
    "cancelled",
    "queued",
    "incomplete",
];

/// Who the answer is: its id, its conversation, and what a server repeats from the request.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct ResponseHead {
    /// The id of the answer.
    pub id: String,
    /// The id of the conversation.
    pub conversation: Option<String>,
    /// When the answer began, in seconds since 1970.
    pub created_at: i64,
    /// Fields that each form of the answer repeats, for example `previous_response_id`. They take the place of the usual values.
    pub echo: JsonMap,
}

/// The seconds since 1970.
pub(super) fn now() -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    now.map_or(0, |now| i64::try_from(now.as_secs()).unwrap_or(i64::MAX))
}

impl ResponseHead {
    /// An answer that begins now.
    pub fn new(id: impl Into<String>, conversation: Option<&str>) -> Self {
        Self {
            id: id.into(),
            conversation: conversation.map(str::to_owned),
            created_at: now(),
            echo: JsonMap::new(),
        }
    }

    /// The answer with this status.
    pub(super) fn payload(&self, status: &str, model: &str, output: Vec<Value>) -> JsonMap {
        let mut payload = JsonMap::new();
        let mut set = |key: &str, value: Value| payload.insert(key.to_owned(), value);
        set("id", json!(self.id));
        set("object", json!("response"));
        set("created_at", json!(self.created_at));
        set("status", json!(status));
        set("model", json!(model));
        set("output", Value::Array(output));
        set("parallel_tool_calls", json!(false));
        set("tool_choice", json!("auto"));
        set("tools", json!([]));
        payload.extend(self.echo.clone());
        if let Some(conversation) = &self.conversation {
            payload.insert("conversation".to_owned(), json!({"id": conversation}));
        }
        payload
    }
}

/// The JSON of the provider that an answer can carry. The latest one is first, because an answer from a stream has them all.
///
/// The object of the provider can be in `response` (an event of a stream) or in `raw_representation`.
fn sources(result: &AgentResponse) -> impl Iterator<Item = &JsonMap> {
    let raw: Vec<_> = result.raw.all::<Value>().collect();
    raw.into_iter().rev().flat_map(|raw| {
        let mut found = Vec::new();
        let mut next = Some(raw);
        while let Some(source) = next.and_then(Value::as_object) {
            found.push(source);
            let inner = source
                .get("response")
                .or_else(|| source.get("raw_representation"));
            next = inner;
        }
        found
    })
}

/// A field of the provider. The properties of the answer can hold it too when `or_property` says so: a program can write there.
fn field<'a>(result: &'a AgentResponse, key: &str, or_property: bool) -> Option<&'a Value> {
    let given = sources(result).find_map(|source| source.get(key).filter(|value| !value.is_null()));
    given.or_else(|| {
        let property = result
            .additional_properties
            .get(key)
            .filter(|_| or_property);
        property.filter(|value| !value.is_null())
    })
}

fn wrong(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::AgentInvalidResponse, text)
}

pub(super) fn status(result: &AgentResponse) -> Result<&'static str> {
    if let Some(given) = field(result, "status", false) {
        let known = STATUSES
            .into_iter()
            .find(|status| given.as_str() == Some(status));
        return known.ok_or_else(|| wrong("AgentResponse status is not a valid Responses status"));
    }
    let reason = result.finish_reason.as_ref();
    Ok(
        if reason.is_some_and(|reason| {
            *reason == FinishReason::LENGTH || *reason == FinishReason::CONTENT_FILTER
        }) {
            "incomplete"
        } else if result.continuation_token.is_some() {
            "in_progress"
        } else {
            "completed"
        },
    )
}

pub(super) fn model(result: &AgentResponse) -> Option<&str> {
    let filled = |model: Option<&'_ str>| model.is_some_and(|model| !model.is_empty());
    let own = result.model.as_deref();
    let given = || field(result, "model", true).and_then(Value::as_str);
    own.filter(|own| filled(Some(own)))
        .or_else(|| given().filter(|given| filled(Some(given))))
}

/// The last fields of an answer: counts, notes, and why it has a gap.
pub(super) fn end(
    payload: &mut JsonMap,
    result: &AgentResponse,
    status: &str,
    is_full: bool,
) -> Result<()> {
    if let Some(metadata) = metadata(result)? {
        payload.insert("metadata".to_owned(), metadata);
    }
    if let Some(usage) = usage(result, is_full)? {
        payload.insert("usage".to_owned(), usage);
    }
    if let Some(error) = field(result, "error", false) {
        payload.insert("error".to_owned(), error.clone());
    }
    if let Some(details) = incomplete_details(result, status) {
        payload.insert("incomplete_details".to_owned(), details);
    }
    Ok(())
}

fn metadata(result: &AgentResponse) -> Result<Option<Value>> {
    let Some(metadata) = field(result, "metadata", true) else {
        return Ok(None);
    };
    let fields = metadata.as_object();
    if fields.is_some_and(|fields| fields.values().all(Value::is_string)) {
        return Ok(Some(metadata.clone()));
    }
    Err(wrong(
        "AgentResponse metadata must be an object with string keys and values",
    ))
}

fn incomplete_details(result: &AgentResponse, status: &str) -> Option<Value> {
    if let Some(given) = field(result, "incomplete_details", true) {
        return Some(given.clone());
    }
    let reason = result
        .finish_reason
        .as_ref()
        .filter(|_| status == "incomplete")?;
    if *reason == FinishReason::LENGTH {
        Some(json!({"reason": "max_output_tokens"}))
    } else if *reason == FinishReason::CONTENT_FILTER {
        Some(json!({"reason": "content_filter"}))
    } else {
        None
    }
}

/// The counts. The form of the API needs all of them, so an answer with a gap in its counts, or with counts that do not fit
/// together, has none. `fills` takes 0 for a missing detail instead. A count that is no count is a mistake.
fn usage(result: &AgentResponse, fills: bool) -> Result<Option<Value>> {
    let given = sources(result).find_map(|source| {
        let is_response = source.get("object").and_then(Value::as_str) == Some("response");
        source
            .get("usage")
            .filter(|usage| is_response && !usage.is_null())
    });
    if let Some(usage) = given.filter(|usage| is_usage(usage)) {
        return Ok(Some(usage.clone()));
    }
    let Some(details) = &result.usage_details else {
        return Ok(None);
    };
    // The counts that are no whole numbers are only in the JSON.
    let all = serde_json::to_value(details).unwrap_or_default();
    let count = |name: &str| match all.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(count) => count.as_u64().map(Some).ok_or_else(|| {
            wrong(format!(
                "AgentResponse usage_details `{name}` must be a non-negative integer"
            ))
        }),
    };
    let input = count(UsageDetails::INPUT)?;
    let output = count(UsageDetails::OUTPUT)?;
    let total = count(UsageDetails::TOTAL)?;
    let detail = |name: &str| count(name).map(|count| count.or(fills.then_some(0)));
    let read = detail(UsageDetails::CACHE_READ)?;
    let written = detail(UsageDetails::CACHE_CREATION)?;
    let reasoning = detail(UsageDetails::REASONING)?;
    let (Some(input), Some(output), Some(read), Some(written), Some(reasoning)) =
        (input, output, read, written, reasoning)
    else {
        return Ok(None);
    };
    let sum = input.saturating_add(output);
    let fits = read.saturating_add(written) <= input
        && reasoning <= output
        && total.is_none_or(|total| total == sum);
    Ok(fits.then(|| {
        json!({
            "input_tokens": input,
            "input_tokens_details": {"cached_tokens": read, "cache_write_tokens": written},
            "output_tokens": output,
            "output_tokens_details": {"reasoning_tokens": reasoning},
            "total_tokens": sum,
        })
    }))
}

/// Whether this has the form of the counts of the API.
fn is_usage(usage: &Value) -> bool {
    let is_count = |value: Option<&Value>| value.is_some_and(Value::is_u64);
    let within =
        |outer: &str, inner: &str| is_count(usage.get(outer).and_then(|outer| outer.get(inner)));
    ["input_tokens", "output_tokens", "total_tokens"]
        .into_iter()
        .all(|key| is_count(usage.get(key)))
        && within("input_tokens_details", "cached_tokens")
        && within("output_tokens_details", "reasoning_tokens")
}
