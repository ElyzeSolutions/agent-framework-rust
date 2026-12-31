//! Options of a request become the fields of the body.

use std::collections::BTreeSet;

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{ChatOptions, ResponseFormat};
use serde_json::Value;

use super::item::{not_empty, wrong};

/// The service wants a limit in each request.
const DEFAULT_MAX_TOKENS: u32 = 1024;

const SAMPLING: [&str; 3] = ["temperature", "top_p", "top_k"];

/// Open options that are no field of the body, or that another part of this crate writes.
const NOT_FIELDS: [&str; 21] = [
    "additional_beta_flags",
    "allow_multiple_tool_calls",
    "betas",
    "continuation_token",
    "conversation_id",
    "extra_body",
    "extra_headers",
    "extra_query",
    "frequency_penalty",
    "instructions",
    "logit_bias",
    "messages",
    "middleware",
    "presence_penalty",
    "response_format",
    "seed",
    "store",
    "stream",
    "thread",
    "timeout",
    "tools",
];

pub(super) fn fields(options: &ChatOptions, default_model: Option<&str>) -> JsonMap {
    let is_field =
        |key: &str| !key.starts_with('_') && !NOT_FIELDS.contains(&key) && !SAMPLING.contains(&key);
    let open = options.extra.iter();
    let open = open.filter(|(key, value)| !value.is_null() && is_field(key));
    let mut fields: JsonMap = open
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let stop = match fields.remove("stop") {
        Some(Value::String(one)) => Some(Value::from(vec![one])),
        other => other,
    };
    let stop = options.stop.clone().map(Value::from).or(stop);
    if let Some(stop) = stop.filter(|_| !fields.contains_key("stop_sequences")) {
        fields.insert("stop_sequences".to_owned(), stop);
    }
    let own_model = fields.get("model").and_then(Value::as_str);
    let model = not_empty(options.model.as_deref())
        .or(not_empty(own_model))
        .or(not_empty(default_model))
        .map(str::to_owned);
    match model {
        Some(model) => fields.insert("model".to_owned(), model.into()),
        None => fields.remove("model"),
    };
    if let Some(limit) = options.max_tokens {
        fields.insert("max_tokens".to_owned(), limit.into());
    }
    fields
        .entry("max_tokens")
        .or_insert_with(|| DEFAULT_MAX_TOKENS.into());
    add_metadata(options, &mut fields);
    warn_about_others(options);
    fields
}

/// The service has a place for the user in the metadata. A user there wins.
fn add_metadata(options: &ChatOptions, fields: &mut JsonMap) {
    let open = fields.remove("user");
    let user = options.user.as_deref();
    let user = user.or_else(|| open.as_ref()?.as_str());
    if let Some(user) = not_empty(user).filter(|_| !options.metadata.contains_key("user_id")) {
        let metadata = fields.entry("metadata").or_insert(Value::Null);
        if metadata.is_null() {
            *metadata = JsonMap::new().into();
        }
        if let Value::Object(metadata) = metadata {
            metadata.entry("user_id").or_insert_with(|| user.into());
        }
    }
    if !options.metadata.is_empty() {
        let metadata = fields.entry("metadata").or_insert(Value::Null);
        if let Value::Object(metadata) = metadata {
            metadata.extend(options.metadata.clone());
        } else {
            *metadata = options.metadata.clone().into();
        }
    }
}

fn warn_about_others(options: &ChatOptions) {
    let open = |name: &str| {
        options
            .extra
            .get(name)
            .is_some_and(|value| !value.is_null())
    };
    let used = |all: &[(&'static str, bool)]| {
        let names = all
            .iter()
            .filter(|(name, is_typed)| *is_typed || open(name));
        names.map(|(name, _)| *name).collect::<Vec<_>>().join(", ")
    };
    let [temperature, top_p, top_k] = SAMPLING;
    let sampling = used(&[
        (temperature, options.temperature.is_some()),
        (top_p, options.top_p.is_some()),
        (top_k, false),
    ]);
    if !sampling.is_empty() {
        tracing::warn!("Ignoring unsupported Anthropic sampling options: {sampling}");
    }
    let others = used(&[
        ("frequency_penalty", options.frequency_penalty.is_some()),
        ("logit_bias", !options.logit_bias.is_empty()),
        ("presence_penalty", options.presence_penalty.is_some()),
        ("seed", options.seed.is_some()),
    ]);
    if !others.is_empty() {
        tracing::warn!("Ignoring options that Anthropic does not have: {others}");
    }
}

/// The names of the beta features: of the client and of this request.
pub(super) fn betas(options: &ChatOptions, client: &[String]) -> Result<BTreeSet<String>> {
    let mut all: BTreeSet<_> = client.iter().cloned().collect();
    for key in ["additional_beta_flags", "betas"] {
        let names = match options.extra.get(key) {
            None | Some(Value::Null) => continue,
            Some(Value::Array(names)) => names,
            Some(_) => return Err(wrong(format!("{key} must be a list of texts."))),
        };
        for name in names {
            let name = name.as_str();
            let name = name.ok_or_else(|| wrong(format!("{key} must be a list of texts.")))?;
            all.insert(name.to_owned());
        }
    }
    all.retain(|name| !name.is_empty());
    Ok(all)
}

/// Adds the form of the answer to `output_config`. Other fields there, for example `effort`, stay.
pub(super) fn add_format(options: &ChatOptions, fields: &mut JsonMap) -> Result<()> {
    let schema = match (
        &options.response_format,
        options.extra.get("response_format"),
    ) {
        (Some(ResponseFormat::Text), _) | (None, None | Some(Value::Null)) => return Ok(()),
        (Some(ResponseFormat::JsonObject), _) => return Err(no_schema()),
        (Some(ResponseFormat::JsonSchema(format)), _) => Value::clone(&format.schema),
        (Some(ResponseFormat::Other(format)), _) | (None, Some(Value::Object(format))) => {
            match open_schema(format)? {
                Some(schema) => schema,
                None => return Ok(()),
            }
        }
        (None, Some(_)) => return Err(wrong("response_format must be a mapping.")),
    };
    let config = fields.entry("output_config").or_insert(Value::Null);
    if config.is_null() {
        *config = JsonMap::new().into();
    }
    let Value::Object(config) = config else {
        return Err(wrong("output_config must be a mapping."));
    };
    let format = super::item::Item::new("json_schema").with("schema", closed(schema));
    config.insert("format".to_owned(), format.into());
    Ok(())
}

/// A schema in the form of other services, in a field `schema`, or alone.
fn open_schema(format: &JsonMap) -> Result<Option<Value>> {
    if let Some(section) = format.get("json_schema") {
        let schema = section.get("schema").cloned();
        return Ok(Some(schema.unwrap_or_else(|| JsonMap::new().into())));
    }
    if let Some(schema) = format.get("schema") {
        return Ok(Some(schema.clone()));
    }
    match format.get("type").and_then(Value::as_str) {
        Some("text") => Ok(None),
        Some("json_object") => Err(no_schema()),
        _ => Ok(Some(format.clone().into())),
    }
}

fn no_schema() -> agent_framework_core::types::Error {
    wrong("Anthropic writes JSON only for a schema. Give a response format with a JSON schema.")
}

/// The service wants that no object of the schema allows other fields.
fn closed(mut schema: Value) -> Value {
    close_objects(&mut schema);
    if let Value::Object(root) = &mut schema {
        root.insert("additionalProperties".to_owned(), false.into());
    }
    schema
}

fn close_objects(schema: &mut Value) {
    let Value::Object(fields) = schema else {
        return;
    };
    if fields.get("type").and_then(Value::as_str) == Some("object") {
        fields
            .entry("additionalProperties")
            .or_insert(Value::Bool(false));
    }
    for (key, value) in fields.iter_mut() {
        match (key.as_str(), value) {
            ("properties" | "$defs" | "definitions", Value::Object(all)) => {
                all.values_mut().for_each(close_objects);
            }
            ("anyOf" | "allOf" | "oneOf" | "prefixItems", Value::Array(all)) => {
                all.iter_mut().for_each(close_objects);
            }
            ("items", value) => close_objects(value),
            _ => {}
        }
    }
}
