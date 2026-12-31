//! The options for sampling, and the instructions.

use agent_framework_core::types::JsonMap;
use agent_framework_core::{ChatOptions, Instructions};
use serde_json::{Value, json};

/// Some models take their own small limit when the request has none.
const DEFAULT_MAX_TOKENS: u32 = 1024;

pub(super) fn inference(options: &ChatOptions) -> JsonMap {
    let mut out = JsonMap::new();
    let limit = options.max_tokens.unwrap_or(DEFAULT_MAX_TOKENS);
    out.insert("maxTokens".to_owned(), limit.into());
    if let Some(temperature) = options.temperature {
        out.insert("temperature".to_owned(), temperature.into());
    }
    if let Some(top_p) = options.top_p {
        out.insert("topP".to_owned(), top_p.into());
    }
    if let Some(stop) = &options.stop {
        out.insert("stopSequences".to_owned(), stop.as_slice().into());
    }
    out
}

/// True when the program asked for nothing.
pub(super) fn is_default(inference: &JsonMap) -> bool {
    inference.len() == 1 && inference.get("maxTokens") == Some(&DEFAULT_MAX_TOKENS.into())
}

/// The instructions as blocks of the field `system`. A part in the form of the service goes out as it is, for example a `cachePoint`.
pub(super) fn instructions(instructions: &Instructions) -> Vec<Value> {
    let parts = match instructions {
        _ if instructions.is_empty() => return Vec::new(),
        Instructions::Text(text) => return vec![json!({"text": text})],
        Instructions::Parts(parts) => parts,
    };
    let block = |part: &Value| match part {
        Value::String(text) => json!({"text": text}),
        // The form of other services: `{"type": "text", "text": "..."}`.
        Value::Object(map) if map.contains_key("type") && map.contains_key("text") => {
            json!({"text": map.get("text")})
        }
        other => other.clone(),
    };
    parts.iter().map(block).collect()
}
