//! Options become fields of the body.

use agent_framework_core::ChatOptions;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use serde_json::Value;

use super::wrong;

/// Open options that the API knows.
const KNOWN: [&str; 22] = [
    "frequency_penalty",
    "guardrails",
    "logprobs",
    "max_tokens",
    "metadata",
    "min_tokens",
    "n",
    "parallel_tool_calls",
    "prediction",
    "presence_penalty",
    "prompt_cache_key",
    "prompt_logprobs",
    "prompt_mode",
    "random_seed",
    "reasoning_effort",
    "repetition_penalty",
    "safe_prompt",
    "service_tier",
    "stop",
    "top_k",
    "top_logprobs",
    "top_prompt_logprobs",
];

/// With these, somebody who may only choose options could send the key of the client to another address.
const OF_TRANSPORT: [&str; 4] = ["http_headers", "retries", "server_url", "timeout_ms"];

/// All fields besides the model, the messages, the tools and the form of the answer.
pub(super) fn write(options: &ChatOptions) -> Result<JsonMap> {
    refuse_transport(options)?;
    refuse_unknown(options)?;
    let mut fields = JsonMap::new();
    let mut set = |name: &str, value: Option<Value>| {
        if let Some(value) = value {
            fields.insert(name.to_owned(), value);
        }
    };
    set("temperature", options.temperature.map(Into::into));
    set("top_p", options.top_p.map(Into::into));
    set("max_tokens", options.max_tokens.map(Into::into));
    set("stop", options.stop.clone().map(Into::into));
    set("random_seed", options.seed.map(Into::into));
    set(
        "frequency_penalty",
        options.frequency_penalty.map(Into::into),
    );
    set("presence_penalty", options.presence_penalty.map(Into::into));
    set(
        "parallel_tool_calls",
        options.allow_multiple_tool_calls.map(Into::into),
    );
    let metadata = Some(&options.metadata).filter(|metadata| !metadata.is_empty());
    set("metadata", metadata.map(serde_json::to_value).transpose()?);
    for (name, value) in options.extra.iter().filter(|(_, value)| !value.is_null()) {
        if !KNOWN.contains(&name.as_str()) {
            return Err(wrong(&format!("Mistral has no option '{name}'.")));
        }
        fields.insert(name.clone(), value.clone());
    }
    Ok(fields)
}

fn refuse_transport(options: &ChatOptions) -> Result<()> {
    let found = OF_TRANSPORT.into_iter();
    let found: Vec<_> = found
        .filter(|name| options.extra.contains_key(*name))
        .collect();
    if found.is_empty() {
        return Ok(());
    }
    let text = format!(
        "Mistral transport arguments cannot be supplied per call: {}. Configure the client instead.",
        found.join(", ")
    );
    Err(Error::new(ErrorKind::InvalidValue, text))
}

/// An option that would do nothing is a mistake that nobody sees. So the client says it.
fn refuse_unknown(options: &ChatOptions) -> Result<()> {
    let unknown = [
        ("logit_bias", !options.logit_bias.is_empty()),
        ("user", options.user.is_some()),
        ("store", options.store == Some(true)),
        ("conversation_id", options.conversation_id.is_some()),
        ("continuation_token", options.continuation_token.is_some()),
    ];
    match unknown.iter().find(|(_, is_set)| *is_set) {
        Some((name, _)) => Err(wrong(&format!("Mistral has no option '{name}'."))),
        None => Ok(()),
    }
}
