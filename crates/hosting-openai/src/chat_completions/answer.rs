//! A finished run as a completion.

use std::time::{SystemTime, UNIX_EPOCH};

use agent_framework_core::types::{AgentResponse, JsonMap, Result, UsageDetails};
use agent_framework_hosting::new_id;
use serde_json::{Value, json};

use super::parts::{Parts, finish_reason, is_shown, open_calls};

/// Who the answer is. All chunks of one answer have the same.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct CompletionHead {
    /// The id of the answer.
    pub id: String,
    /// When the answer began, in seconds since 1970.
    pub created: i64,
    /// The model. An answer that knows its model shows that one.
    pub model: String,
    /// The class of service.
    pub service_tier: String,
}

impl CompletionHead {
    /// An answer that begins now, with a new id.
    pub fn new(model: impl Into<String>) -> Self {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        Self {
            id: new_id("chatcmpl").replacen('_', "-", 1),
            created: now.map_or(0, |now| i64::try_from(now.as_secs()).unwrap_or(i64::MAX)),
            model: model.into(),
            service_tier: "default".to_owned(),
        }
    }
}

/// Turns a finished run into an answer with one choice.
///
/// The API has one message, so it has the texts of all messages of the agent. Calls that the agent ran itself are left out.
///
/// # Errors
///
/// The API has no form for the answer: the agent asks for an approval, or a call of the caller's tools is not complete.
pub fn completion_from_run(answer: &AgentResponse, head: &CompletionHead) -> Result<Value> {
    let mut parts = Parts::default();
    let (mut text, mut refusal) = (String::new(), String::new());
    let (mut notes, mut audio) = (Vec::new(), None);
    let messages = answer.messages.iter();
    let messages = messages.filter(|message| is_shown(Some(&message.role)));
    for content in messages.flat_map(|message| &message.contents) {
        parts.begin();
        for (key, value) in parts.piece(content)?.unwrap_or_default() {
            match (key.as_str(), value) {
                ("content", Value::String(piece)) => text.push_str(&piece),
                ("refusal", Value::String(piece)) => refusal.push_str(&piece),
                ("annotations", Value::Array(more)) => notes.extend(more),
                (_, value) => audio = Some(value),
            }
        }
    }
    let calls = open_calls(answer)?;
    let reason = finish_reason(answer, !calls.is_empty());
    let mut message = JsonMap::new();
    let mut set = |key: &str, value: Value| message.insert(key.to_owned(), value);
    set("role", json!("assistant"));
    // An answer without a word is an empty text. Only one with something else has no text at all.
    let has_more = !calls.is_empty() || !refusal.is_empty() || audio.is_some();
    set(
        "content",
        if text.is_empty() && has_more {
            Value::Null
        } else {
            json!(text)
        },
    );
    set(
        "refusal",
        if refusal.is_empty() {
            Value::Null
        } else {
            json!(refusal)
        },
    );
    if !notes.is_empty() {
        set("annotations", Value::Array(notes));
    }
    if let Some(audio) = audio {
        set("audio", audio);
    }
    if !calls.is_empty() {
        set("tool_calls", Value::Array(calls));
    }
    let model = answer.model.as_deref().filter(|model| !model.is_empty());
    Ok(json!({
        "id": head.id,
        "object": "chat.completion",
        "created": head.created,
        "model": model.unwrap_or(&head.model),
        "choices": [{"index": 0, "message": message, "logprobs": null, "finish_reason": reason}],
        "usage": usage(answer),
        "service_tier": head.service_tier,
    }))
}

/// The counts. A client reads them as numbers, so a count that is not known is 0.
pub(super) fn usage(answer: &AgentResponse) -> Value {
    let count = |name: &str| {
        let count = answer
            .usage_details
            .as_ref()
            .and_then(|usage| usage.get(name));
        count.map(|count| count.max(0))
    };
    let or_zero = |name: &str| count(name).unwrap_or(0);
    let (input, output) = (or_zero(UsageDetails::INPUT), or_zero(UsageDetails::OUTPUT));
    json!({
        "prompt_tokens": input,
        "completion_tokens": output,
        "total_tokens": count(UsageDetails::TOTAL).unwrap_or(input.saturating_add(output)),
        "prompt_tokens_details": {
            "cached_tokens": or_zero(UsageDetails::CACHE_READ),
            "audio_tokens": or_zero("prompt/audio_tokens"),
        },
        "completion_tokens_details": {
            "reasoning_tokens": or_zero(UsageDetails::REASONING),
            "audio_tokens": or_zero("completion/audio_tokens"),
            "accepted_prediction_tokens": or_zero("completion/accepted_prediction_tokens"),
            "rejected_prediction_tokens": or_zero("completion/rejected_prediction_tokens"),
        },
    })
}
