//! Options become fields of the body, and the ones of the model fields of `options` inside of it.

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{ChatOptions, ResponseFormat};
use serde_json::{Value, json};

use super::wrong;

/// Open options that belong to the model.
const OF_MODEL: [&str; 21] = [
    "frequency_penalty",
    "main_gpu",
    "min_p",
    "num_batch",
    "num_ctx",
    "num_gpu",
    "num_keep",
    "num_predict",
    "num_thread",
    "numa",
    "penalize_newline",
    "presence_penalty",
    "repeat_last_n",
    "repeat_penalty",
    "seed",
    "temperature",
    "top_k",
    "top_p",
    "typical_p",
    "use_mmap",
    "stop",
];

/// Open options that stand beside the messages.
const OF_REQUEST: [&str; 5] = ["format", "keep_alive", "logprobs", "think", "top_logprobs"];

/// All fields besides the model, the messages and the tools.
pub(super) fn write(options: &ChatOptions) -> Result<JsonMap> {
    refuse_unknown(options)?;
    let mut fields = JsonMap::new();
    let mut model = JsonMap::new();
    let mut set = |name: &str, value: Option<Value>| {
        if let Some(value) = value {
            model.insert(name.to_owned(), value);
        }
    };
    set("temperature", options.temperature.map(Into::into));
    set("top_p", options.top_p.map(Into::into));
    set("num_predict", options.max_tokens.map(Into::into));
    set("stop", options.stop.clone().map(Into::into));
    set("seed", options.seed.map(Into::into));
    set(
        "frequency_penalty",
        options.frequency_penalty.map(Into::into),
    );
    set("presence_penalty", options.presence_penalty.map(Into::into));
    if let Some(form) = options.response_format.as_ref().and_then(form) {
        fields.insert("format".to_owned(), form);
    }
    for (name, value) in &options.extra {
        match (name.as_str(), value) {
            (_, Value::Null) => {}
            ("options", Value::Object(more)) => {
                model.extend(
                    more.iter()
                        .map(|(name, value)| (name.clone(), value.clone())),
                );
            }
            ("stop", Value::String(word)) => {
                model.insert("stop".to_owned(), json!([word]));
            }
            (name, value) if OF_MODEL.contains(&name) => {
                model.insert(name.to_owned(), value.clone());
            }
            (name, value) if OF_REQUEST.contains(&name) => {
                fields.insert(name.to_owned(), value.clone());
            }
            (name, _) => {
                return Err(wrong(&format!(
                    "Ollama has no option '{name}'. An option of the model that this client does not know belongs into the map \
                     'options'."
                )));
            }
        }
    }
    if !model.is_empty() {
        fields.insert("options".to_owned(), model.into());
    }
    Ok(fields)
}

/// Ollama takes the word `json`, or a JSON schema.
fn form(format: &ResponseFormat) -> Option<Value> {
    let json = || Some("json".into());
    match format {
        ResponseFormat::Text => None,
        ResponseFormat::JsonObject => json(),
        ResponseFormat::JsonSchema(format) => Some(Value::clone(&format.schema)),
        ResponseFormat::Other(map) => {
            let schema = map.get("json_schema").and_then(|it| it.get("schema"));
            match map.get("type").and_then(Value::as_str) {
                Some("text") => None,
                Some("json_object") => json(),
                Some("json_schema") => schema.or_else(|| map.get("schema")).cloned().or_else(json),
                _ => Some(map.clone().into()),
            }
        }
    }
}

/// An option that would do nothing is a mistake that nobody sees. So the client says it.
fn refuse_unknown(options: &ChatOptions) -> Result<()> {
    let unknown = [
        ("logit_bias", !options.logit_bias.is_empty()),
        ("metadata", !options.metadata.is_empty()),
        ("user", options.user.is_some()),
        ("store", options.store == Some(true)),
        ("conversation_id", options.conversation_id.is_some()),
        ("continuation_token", options.continuation_token.is_some()),
        (
            "allow_multiple_tool_calls",
            options.allow_multiple_tool_calls == Some(false),
        ),
    ];
    match unknown.iter().find(|(_, is_set)| *is_set) {
        Some((name, _)) => Err(wrong(&format!("Ollama has no option '{name}'."))),
        None => Ok(()),
    }
}
