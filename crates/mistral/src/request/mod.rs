//! Turns messages and options into the body of a request.

mod format;
mod messages;
mod options;
mod tools;

use agent_framework_core::transcript::unique_call_ids;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{ChatOptions, ChatRequest, Delivery, Instructions};
use serde_json::Value;

use crate::errors::Failure;

/// How the errors of a request begin.
pub(crate) fn failure(streamed: bool) -> Failure {
    Failure {
        what: if streamed { "streaming chat" } else { "chat" },
        failed: ErrorKind::ChatClient,
        wrong_login: ErrorKind::ChatClientInvalidAuth,
        wrong_request: ErrorKind::ChatClientInvalidRequest,
        wrong_answer: ErrorKind::ChatClientInvalidResponse,
    }
}

pub(crate) fn write(request: &ChatRequest, model: Option<&str>) -> Result<JsonMap> {
    let chosen = &request.options;
    chosen.validate()?;
    let mut fields = options::write(chosen)?;
    let own = chosen.model.as_deref().filter(|model| !model.is_empty());
    let model = own.or(model).ok_or_else(|| {
        let text = "Mistral model is required. Set via model parameter or MISTRAL_CHAT_MODEL environment variable.";
        Error::new(ErrorKind::InvalidValue, text)
    })?;
    fields.insert("model".to_owned(), model.into());
    let streamed = request.delivery == Delivery::Streamed;
    fields.insert("stream".to_owned(), streamed.into());
    let entries = unique_call_ids(request.messages.entries());
    let visible = entries.iter().filter(|entry| !entry.is_excluded());
    let messages = messages::write(instructions(chosen)?, visible.map(|entry| &*entry.message));
    fields.insert("messages".to_owned(), messages.into());
    tools::add(chosen, &mut fields)?;
    if let Some(format) = chosen.response_format.as_ref().and_then(format::write) {
        fields.insert("response_format".to_owned(), format);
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
                    .ok_or_else(|| wrong("Mistral takes instructions only as text."))
            };
            let texts = parts.iter().map(text).collect::<Result<Vec<_>>>()?;
            texts.join("\n")
        }
    };
    Ok(Some(text).filter(|text| !text.is_empty()))
}

fn wrong(text: &str) -> Error {
    Error::new(ErrorKind::ChatClientInvalidRequest, text)
}
