//! Options become fields of the body, and the settings of the generation inside of it.

use agent_framework_core::ChatOptions;
use agent_framework_core::types::{JsonMap, Result};
use serde_json::{Value, json};

use super::format::Form;
use super::{camel, format, schema, wrong};

/// Fields that stand beside the messages. All others belong into `generationConfig`.
const OUTER: [&str; 9] = [
    "cachedContent",
    "labels",
    "modelArmorConfig",
    "outputConfig",
    "safetySettings",
    "serviceTier",
    "store",
    "systemInstruction",
    "toolConfig",
];

/// Open options that this crate reads itself, or that another part of the request has already.
const READ_ELSEWHERE: [&str; 7] = [
    "automatic_continuation",
    "instructions",
    "model",
    "response_format",
    "response_schema",
    "tool_choice",
    "tools",
];

/// The fields of the body besides the messages and the tools, and whether the client asks for the next piece of a cut answer.
pub(super) fn write(options: &ChatOptions, is_vertex: bool) -> Result<(JsonMap, bool)> {
    refuse_unknown(options)?;
    let mut outer = JsonMap::new();
    let mut generation = JsonMap::new();
    let mut set = |name: &str, value: Option<Value>| {
        if let Some(value) = value {
            generation.insert(name.to_owned(), value);
        }
    };
    set("temperature", options.temperature.map(Into::into));
    set("topP", options.top_p.map(Into::into));
    set("maxOutputTokens", options.max_tokens.map(Into::into));
    set("stopSequences", options.stop.clone().map(Into::into));
    set("seed", options.seed.map(Into::into));
    set(
        "frequencyPenalty",
        options.frequency_penalty.map(Into::into),
    );
    set("presencePenalty", options.presence_penalty.map(Into::into));
    for (name, value) in &options.extra {
        if value.is_null() || READ_ELSEWHERE.contains(&name.as_str()) {
            continue;
        }
        let (name, value) = open(name, value)?;
        let place = if OUTER.contains(&name.as_str()) {
            &mut outer
        } else {
            &mut generation
        };
        place.insert(name, value);
    }
    add_store(options, is_vertex, &mut outer)?;
    add_form(options, &mut generation)?;
    if !generation.is_empty() {
        outer.insert("generationConfig".to_owned(), generation.into());
    }
    let off = options.extra.get("automatic_continuation") == Some(&Value::Bool(false));
    Ok((outer, !off))
}

/// One open option, with the name and the value that the service wants.
fn open(name: &str, value: &Value) -> Result<(String, Value)> {
    let name = camel(name);
    let known = match name.as_str() {
        "maxTokens" => "maxOutputTokens",
        "stop" => "stopSequences",
        "generationOutputConfig" => "outputConfig",
        "modelSelectionConfig" => "modelConfig",
        other => other,
    };
    let value = match (known, value) {
        ("stopSequences", Value::String(word)) => json!([word]),
        ("systemInstruction", Value::String(text)) => {
            json!({"role": "user", "parts": [{"text": text}]})
        }
        ("candidateCount", count) => {
            // The client reads only the first candidate, and each other one would cost money for nothing.
            if *count != 1 && *count != 1.0 && *count != "1" {
                return Err(wrong(&format!(
                    "Gemini chat client supports a single candidate. Remove candidate_count or set it to 1; \
                     candidate_count={count} would silently drop every candidate but the first."
                )));
            }
            1.into()
        }
        ("thinkingConfig", Value::Object(fields)) => {
            let fields = fields.iter().filter(|(_, value)| !value.is_null());
            let fields: JsonMap = fields.map(|(name, it)| (camel(name), it.clone())).collect();
            fields.into()
        }
        (_, value) => value.clone(),
    };
    Ok((known.to_owned(), value))
}

fn add_form(options: &ChatOptions, generation: &mut JsonMap) -> Result<()> {
    let own = options
        .extra
        .get("response_schema")
        .filter(|it| !it.is_null());
    let (name, schema) = match (own, format::read(options.response_format.as_ref())) {
        (None, Form::Free) => return Ok(()),
        (Some(own), _) => ("responseSchema", Some(schema::own_form(own)?)),
        (None, Form::Json(schema)) => ("responseJsonSchema", schema),
    };
    let json = "application/json";
    generation.insert("responseMimeType".to_owned(), json.into());
    if let Some(schema) = schema {
        generation.insert(name.to_owned(), schema);
    }
    Ok(())
}

/// Only the Developer API can keep a request in its logs.
fn add_store(options: &ChatOptions, is_vertex: bool, outer: &mut JsonMap) -> Result<()> {
    if let Some(store) = options.store {
        outer.insert("store".to_owned(), store.into());
    }
    if is_vertex && outer.remove("store").is_some_and(|store| store == true) {
        return Err(wrong("Vertex AI has no option 'store'."));
    }
    Ok(())
}

/// An option that would do nothing is a mistake that nobody sees. So the client says it.
fn refuse_unknown(options: &ChatOptions) -> Result<()> {
    let unknown = [
        ("logit_bias", !options.logit_bias.is_empty()),
        ("metadata", !options.metadata.is_empty()),
        ("user", options.user.is_some()),
        ("conversation_id", options.conversation_id.is_some()),
        ("continuation_token", options.continuation_token.is_some()),
        (
            "allow_multiple_tool_calls",
            options.allow_multiple_tool_calls == Some(false),
        ),
    ];
    match unknown.iter().find(|(_, is_set)| *is_set) {
        Some((name, _)) => Err(wrong(&format!("Gemini has no option '{name}'."))),
        None => Ok(()),
    }
}
