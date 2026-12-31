//! Turns messages and options into the body of a request.

mod config;
mod format;
pub(crate) mod media;
mod messages;
mod schema;
mod tools;

use std::fmt;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{ChatOptions, ChatRequest, Instructions};
use serde_json::{Value, json};

use crate::signatures::Signatures;

/// A request before it is sent.
#[derive(Clone, PartialEq)]
#[non_exhaustive]
pub struct RequestBody {
    /// The model. It is a part of the path, not of the body.
    pub model: String,
    /// The fields of the body.
    pub fields: JsonMap,
    pub(crate) may_go_on: bool,
}

/// The body can hold data of people, so only names are shown.
impl fmt::Debug for RequestBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let fields: Vec<_> = self.fields.keys().collect();
        f.debug_struct("RequestBody")
            .field("model", &self.model)
            .field("fields", &fields)
            .finish_non_exhaustive()
    }
}

impl RequestBody {
    /// The JSON text for the service.
    ///
    /// # Errors
    ///
    /// Never for a body that this crate made.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&self.fields)?)
    }
}

/// What one client knows when it writes a request.
pub(crate) struct Writer<'a> {
    pub(crate) model: Option<&'a str>,
    pub(crate) is_vertex: bool,
    pub(crate) signatures: &'a Signatures,
}

impl Writer<'_> {
    pub(crate) fn write(&self, request: &ChatRequest) -> Result<RequestBody> {
        let options = &request.options;
        options.validate()?;
        let model = options.model.as_deref().filter(|model| !model.is_empty());
        let model = model.or(self.model).ok_or_else(|| {
            let text = "Gemini model is required. Set via model parameter or GOOGLE_MODEL environment variable.";
            Error::new(ErrorKind::InvalidValue, text)
        })?;
        let (system, contents) = messages::write(request.messages.visible(), self.signatures)?;
        let (mut fields, may_go_on) = config::write(options, self.is_vertex)?;
        if let Some(system) = instructions(options, system)? {
            let system = json!({"role": "user", "parts": [{"text": system}]});
            fields.insert("systemInstruction".to_owned(), system);
        }
        fields.insert("contents".to_owned(), contents.into());
        tools::add(options, self.is_vertex, &mut fields)?;
        Ok(RequestBody {
            model: model.to_owned(),
            fields,
            may_go_on,
        })
    }
}

/// The instructions of the options stand before the system messages.
fn instructions(options: &ChatOptions, system: Option<String>) -> Result<Option<String>> {
    let first = match &options.instructions {
        None => None,
        Some(Instructions::Text(text)) => Some(text.clone()),
        Some(Instructions::Parts(parts)) => {
            let text = |part: &Value| {
                let text = part.as_str().or_else(|| part.get("text")?.as_str());
                text.map(str::to_owned)
                    .ok_or_else(|| wrong("Gemini takes instructions only as text."))
            };
            let texts = parts.iter().map(text).collect::<Result<Vec<_>>>()?;
            Some(texts.join("\n"))
        }
    };
    let first = first.filter(|text| !text.is_empty());
    Ok(match (first, system) {
        (Some(first), Some(system)) => Some(format!("{first}\n{system}")),
        (first, system) => first.or(system),
    })
}

fn wrong(text: &str) -> Error {
    Error::new(ErrorKind::ChatClientInvalidRequest, text)
}

/// `max_output_tokens` becomes `maxOutputTokens`. A name in this form stays as it is.
fn camel(name: &str) -> String {
    let mut words = name.split('_');
    let mut all = words.next().unwrap_or_default().to_owned();
    for word in words {
        let mut letters = word.chars();
        all.extend(letters.next().map(|first| first.to_ascii_uppercase()));
        all.push_str(letters.as_str());
    }
    all
}
