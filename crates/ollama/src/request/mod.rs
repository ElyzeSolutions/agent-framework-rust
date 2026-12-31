//! Turns messages and options into the body of a request.

mod messages;
mod options;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{
    ChatOptions, ChatRequest, Delivery, Instructions, ToolMode, ToolRunner,
};
use serde_json::{Value, json};

use crate::errors::Failure;

/// How the errors of a request begin.
pub(crate) fn failure(streamed: bool) -> Failure {
    let words = if streamed {
        "Ollama streaming chat request failed"
    } else {
        "Ollama chat request failed"
    };
    Failure(ErrorKind::ChatClient, words)
}

pub(crate) fn write(request: &ChatRequest, model: &str) -> Result<JsonMap> {
    let chosen = &request.options;
    chosen.validate()?;
    let mut fields = options::write(chosen)?;
    let own = chosen.model.as_deref().filter(|model| !model.is_empty());
    fields.insert("model".to_owned(), own.unwrap_or(model).into());
    let streamed = request.delivery == Delivery::Streamed;
    fields.insert("stream".to_owned(), streamed.into());
    let messages = messages::write(instructions(chosen)?, request.messages.visible())?;
    if messages.is_empty() {
        return Err(wrong("Messages are required for chat completions"));
    }
    fields.insert("messages".to_owned(), messages.into());
    let tools = tools(chosen)?;
    if !tools.is_empty() {
        fields.insert("tools".to_owned(), tools.into());
    }
    Ok(fields)
}

fn instructions(options: &ChatOptions) -> Result<Option<String>> {
    let text = match &options.instructions {
        None => return Ok(None),
        Some(Instructions::Text(text)) => text.clone(),
        Some(Instructions::Parts(parts)) => {
            let text = |part: &Value| {
                let text = part.as_str().or_else(|| part.get("text")?.as_str());
                text.map(str::to_owned)
                    .ok_or_else(|| wrong("Ollama takes instructions only as text."))
            };
            let texts = parts.iter().map(text).collect::<Result<Vec<_>>>()?;
            texts.join("\n")
        }
    };
    Ok(Some(text).filter(|text| !text.is_empty()))
}

/// Ollama has no option for the choice of a tool. A choice that it cannot keep is an error and never the same as `auto`.
fn tools(options: &ChatOptions) -> Result<Vec<Value>> {
    if let Some(choice) = &options.tool_choice {
        choice.validate()?;
        if choice.mode == ToolMode::Required {
            return Err(wrong(
                "Ollama does not support tool_choice mode 'required'. Use 'auto' or 'none'.",
            ));
        }
        if choice.allowed.is_some() {
            return Err(wrong(
                "Ollama does not support tool_choice 'allowed_tools'. Pass only the tools you want to allow.",
            ));
        }
        if choice.mode == ToolMode::None {
            return Ok(Vec::new());
        }
    }
    let tools = options.tools.iter().map(|tool| {
        if let ToolRunner::Service(own) = tool.runner() {
            return Value::Object(JsonMap::clone(own));
        }
        let spec = tool.spec();
        json!({
            "type": "function",
            "function": {
                "name": spec.name,
                "description": spec.description,
                "parameters": *spec.parameters,
            },
        })
    });
    Ok(tools.collect())
}

fn wrong(text: &str) -> Error {
    Error::new(ErrorKind::ChatClientInvalidRequest, text)
}
