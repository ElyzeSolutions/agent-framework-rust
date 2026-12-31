//! Turns messages and options into the body of a Converse request.
//!
//! The same input gives the same bytes: the prompt cache of the service counts from the start of the request.

mod blocks;
mod format;
mod history;
mod messages;
mod options;
mod results;
mod tools;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{ChatRequest, Delivery, ToolChoice, ToolMode};
use serde_json::{Value, json};

use messages::{Conversation, ToolHistory};

/// The body of a request before it is written.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct RequestBody {
    /// The model. It is a part of the path and not of the body.
    pub model: String,
    /// The fields of the Converse API.
    pub fields: JsonMap,
}

impl RequestBody {
    /// The JSON text for the service.
    ///
    /// # Errors
    ///
    /// Never for a body that this module made.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&self.fields)?)
    }
}

/// The options that a prompt in Prompt Management has itself. The service refuses a request with one of them.
const IN_THE_PROMPT: [&str; 4] = [
    "inferenceConfig",
    "system",
    "toolConfig",
    "additionalModelRequestFields",
];

/// Checks the request and writes its body. The order of the checks decides which error a program sees.
pub(crate) fn write(request: &ChatRequest, default_model: Option<&str>) -> Result<RequestBody> {
    let options = &request.options;
    options.validate()?;
    let more = &options.extra;
    let model = match more.get("modelId").and_then(Value::as_str) {
        Some(model) => Some(model),
        None => options.model.as_deref().or(default_model),
    };
    let model = model.filter(|model| !model.is_empty()).ok_or_else(|| {
        let text = "Bedrock model is required. Set via chat options or BEDROCK_CHAT_MODEL environment variable.";
        Error::new(ErrorKind::InvalidValue, text)
    })?;
    let is_prompt = model.contains(":prompt/");

    let mut fields = JsonMap::new();
    let own_tools = tools::config(options)?;
    let is_none = |choice: &ToolChoice| choice.mode() == ToolMode::None;
    // An empty list of allowed tools says the same as the choice "none".
    let has_no_choice = options.tool_choice.as_ref().is_some_and(is_none)
        || own_tools.is_none() && options.allowed_tools().is_limited();
    // Without `toolConfig` the service refuses calls and results in the history. A prompt has its own tools.
    let has_tools = own_tools.is_some() || more.contains_key("toolConfig") || is_prompt;
    let history = if has_no_choice && !has_tools {
        ToolHistory::Text
    } else {
        ToolHistory::Blocks
    };
    let Conversation {
        mut system,
        messages,
        called,
    } = messages::write(request.messages.entries(), history)?;
    if messages.is_empty() && !more.contains_key("messages") {
        let text = "At least one non-system message is required for Bedrock requests.";
        return Err(Error::new(ErrorKind::InvalidValue, text));
    }
    fields.insert("messages".to_owned(), messages.into());
    if let Some(instructions) = &options.instructions {
        system.splice(0..0, options::instructions(instructions));
    }
    if !system.is_empty() {
        fields.insert("system".to_owned(), system.into());
    }
    let inference = options::inference(options);
    if !(is_prompt && options::is_default(&inference)) {
        fields.insert("inferenceConfig".to_owned(), inference.into());
    }
    if let Some(tools) = own_tools {
        fields.insert("toolConfig".to_owned(), tools);
    } else if !has_tools && history == ToolHistory::Blocks && !called.is_empty() {
        let tools: Vec<_> = called.iter().map(|name| tools::known(name)).collect();
        fields.insert("toolConfig".to_owned(), json!({"tools": tools}));
    }
    if let Some(output) = format::output_config(options.response_format.as_ref())? {
        fields.insert("outputConfig".to_owned(), output);
    }
    for (key, value) in more {
        if key != "modelId" && !value.is_null() {
            fields.insert(key.clone(), value.clone());
        }
    }
    if is_prompt {
        remove_fields_of_the_prompt(&mut fields);
    }
    if request.delivery == Delivery::Whole
        && let Some(Value::Object(guardrail)) = fields.get_mut("guardrailConfig")
    {
        // Only a stream has it, and the service refuses it otherwise.
        guardrail.remove("streamProcessingMode");
    }
    Ok(RequestBody {
        model: model.to_owned(),
        fields,
    })
}

fn remove_fields_of_the_prompt(fields: &mut JsonMap) {
    let removed: Vec<_> = IN_THE_PROMPT
        .into_iter()
        .filter(|key| fields.remove(*key).is_some())
        .collect();
    if !removed.is_empty() {
        // Safe in a log: `join` gives the names of options.
        tracing::warn!(
            "Converse does not accept {} with a Prompt Management prompt; they are omitted from the request. Define them on the \
             prompt in Prompt Management instead.",
            removed.join(", ")
        );
    }
}
