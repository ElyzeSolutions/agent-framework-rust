//! The differences between Foundry Local and the API of `OpenAI`.

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{BoxFuture, ChatOptions, ChatRequest};
use agent_framework_openai::completions::{CompletionBody, CompletionDialect};
use serde_json::Value;

use crate::setup::{prepare, run_alone};
use crate::{Download, LocalModel};

/// The web service ignores these settings, so a program would wait for an effect in vain.
const NOT_SUPPORTED: [&str; 2] = ["do_sample", "early_stopping"];

pub(crate) struct FoundryLocal {
    pub(crate) model: Arc<dyn LocalModel>,
    pub(crate) download: Download,
    /// The model is loaded with the first request.
    pub(crate) is_lazy: bool,
}

impl CompletionDialect for FoundryLocal {
    fn finish(&self, body: &mut CompletionBody, request: &ChatRequest) -> Result<()> {
        write_metadata(&mut body.fields, &request.options)?;
        let fields = &mut body.fields;
        // The service knows only the old name.
        if let Some(limit) = fields.remove("max_completion_tokens") {
            fields.entry("max_tokens").or_insert(limit);
        }
        write_format(fields);
        // After a required call the loop lets the model choose, and there the form of the answer is right.
        let is_first = request.call.index <= 1;
        let has_format = fields.contains_key("response_format");
        let choice = fields.get("tool_choice");
        let is_named = choice
            .and_then(|choice| choice.get("type"))
            .is_some_and(|kind| kind == "function");
        if is_named || choice.is_some_and(|mode| mode == "required") {
            // The form of the answer is stronger than a tool that the model must call. So it waits for the last answer.
            fields.remove("response_format");
        }
        let is_automatic = fields.get("tool_choice").is_none_or(|mode| mode == "auto");
        if is_first && has_format && is_automatic && !body.tools.is_empty() {
            return Err(refused(
                "Foundry Local does not support structured output with automatic tool selection. Use a required or named tool choice, or \
                 request the structured final response separately.",
            ));
        }
        Ok(())
    }

    fn before_request<'a>(&'a self, model: Option<&'a str>) -> BoxFuture<'a, Result<()>> {
        // Another model is the work of the program.
        if !self.is_lazy || model != Some(self.model.id()) {
            return Box::pin(std::future::ready(Ok(())));
        }
        Box::pin(async {
            // Without the lock: another client can be at work with another model for minutes.
            if self.model.is_loaded().await? {
                return Ok(());
            }
            let (model, download) = (Arc::clone(&self.model), self.download.clone());
            run_alone(async move {
                if model.is_loaded().await? {
                    return Ok(());
                }
                prepare(model.as_ref(), &download).await
            })
            .await
        })
    }
}

/// Settings of the decoder go out as texts in `metadata`. The later place wins: `metadata`, then the one of `extra_body`, then `top_k`.
fn write_metadata(fields: &mut JsonMap, options: &ChatOptions) -> Result<()> {
    let extra = &options.extra;
    let empty = JsonMap::new();
    let body = match extra.get("extra_body") {
        Some(Value::Object(body)) => body,
        _ => &empty,
    };
    let open = mapping("metadata", extra)?.unwrap_or(&empty);
    let inner = mapping("metadata", body)?.unwrap_or(&empty);
    for name in NOT_SUPPORTED {
        let places = [extra, body, &options.metadata, open, inner];
        if places.iter().any(|place| place.contains_key(name)) {
            let text = format!("{name} is not supported by the Foundry Local HTTP service.");
            return Err(refused(text));
        }
    }
    let mut metadata = options.metadata.clone();
    metadata.extend(open.clone());
    metadata.extend(inner.clone());
    if let Some(top_k) = extra.get("top_k").filter(|value| !value.is_null()) {
        let text = match top_k {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        metadata.insert("top_k".to_owned(), text.into());
        if !body.contains_key("top_k") {
            fields.remove("top_k");
        }
    }
    if metadata.is_empty() {
        fields.remove("metadata");
    } else {
        fields.insert("metadata".to_owned(), metadata.into());
    }
    Ok(())
}

fn mapping<'a>(name: &str, place: &'a JsonMap) -> Result<Option<&'a JsonMap>> {
    match place.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(map)) => Ok(Some(map)),
        Some(_) => Err(refused(format!("{name} must be a mapping."))),
    }
}

/// The service wants the schema alone, without a name around it.
fn write_format(fields: &mut JsonMap) {
    let Some(Value::Object(mut format)) = fields.remove("response_format") else {
        return;
    };
    let format = match format.get("type").and_then(Value::as_str) {
        // It is the default, and written out it stops the model from choosing a tool.
        Some("text") => return,
        Some("json_object") => format,
        Some("json_schema") => {
            if let Some(Value::Object(named)) = format.get_mut("json_schema")
                && let Some(schema) = named.remove("schema")
            {
                format.insert("json_schema".to_owned(), schema);
            }
            format
        }
        _ => JsonMap::from_iter([
            ("type".to_owned(), "json_schema".into()),
            ("json_schema".to_owned(), format.into()),
        ]),
    };
    fields.insert("response_format".to_owned(), format.into());
}

fn refused(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::ChatClientInvalidRequest, text)
}
