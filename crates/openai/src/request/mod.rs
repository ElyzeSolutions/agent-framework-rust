//! Turns messages and options into the body of a request.
//!
//! The same input gives the same bytes: the prompt cache of the service counts from the start of the request.

mod annotations;
pub(crate) mod calls;
mod computer;
mod dialect;
pub(crate) mod format;
mod groups;
mod hosted;
mod input;
pub(crate) mod item;
mod mcp;
pub(crate) mod options;
pub(crate) mod parts;
pub(crate) mod raw_cache;
mod reasoning;
mod search;
mod shell;
pub(crate) mod strict;
pub(crate) mod tools;

use std::collections::BTreeMap;
use std::fmt;

use agent_framework_core::transcript::unique_call_ids;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{ChatOptions, ChatRequest, Delivery, Instructions};
use serde::ser::{Serialize, SerializeMap, Serializer};
use serde_json::Value;

pub use dialect::{Dialect, OpenAi};
pub use hosted::{
    CodeInterpreter, FileSearch, HostedMcpServer, ImageGeneration, McpApproval, UserLocation,
    WebSearch, computer, hosted_shell, local_shell, tool_search,
};
pub(crate) use options::stored_conversation;
pub use raw_cache::JsonText;
pub use strict::exact_arguments;
pub(crate) use tools::{ToolCache, local_shell as local_shell_name};

pub(crate) use search::wrong;

use item::{Item, not_empty};

/// The body of a request before it is written.
///
/// It is written as one JSON object with `fields`, `tools` and `input`.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct RequestBody {
    /// All fields besides the two lists.
    pub fields: JsonMap,
    /// The tools, already as JSON text. The field is left out without any tool.
    pub tools: Vec<JsonText>,
    /// The messages and the items between them.
    pub input: Vec<Value>,
}

/// The body can hold data of people, so only names and sizes are shown.
impl fmt::Debug for RequestBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let fields: Vec<_> = self.fields.keys().collect();
        f.debug_struct("RequestBody")
            .field("fields", &fields)
            .field("tools", &self.tools)
            .field("input", &self.input.len())
            .finish()
    }
}

impl RequestBody {
    /// The JSON text for the service.
    ///
    /// # Errors
    ///
    /// Never for a body that this module made.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(self)?)
    }

    /// The body as one JSON value, for a program that looks into it.
    ///
    /// # Errors
    ///
    /// Never for a body that this module made.
    pub fn to_json(&self) -> Result<Value> {
        Ok(serde_json::from_slice(&self.to_bytes()?)?)
    }
}

impl Serialize for RequestBody {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        write_body(
            serializer,
            &self.fields,
            &self.tools,
            ("input", &self.input),
        )
    }
}

/// Writes the body of a request without a client, for a program that needs parts of it in another place.
///
/// # Errors
///
/// The same ones that a client with this dialect gives before it sends the request.
pub fn write(
    request: &ChatRequest,
    model: Option<&str>,
    dialect: &dyn Dialect,
) -> Result<RequestBody> {
    let tools = &ToolCache::default();
    let writer = Writer {
        model,
        tools,
        dialect,
    };
    writer.write(request)
}

/// Writes a body. The long list is the last field, and the fields are in alphabetical order.
pub(crate) fn write_body<S: Serializer>(
    serializer: S,
    fields: &JsonMap,
    tools: &[JsonText],
    (name, list): (&'static str, &[Value]),
) -> Result<S::Ok, S::Error> {
    let fields: BTreeMap<_, _> = fields.iter().collect();
    let mut map = serializer.serialize_map(None)?;
    for (key, value) in fields {
        if key != name && (key != "tools" || tools.is_empty()) {
            map.serialize_entry(key, value)?;
        }
    }
    if !tools.is_empty() {
        map.serialize_entry("tools", tools)?;
    }
    map.serialize_entry(name, list)?;
    map.end()
}

/// What one client knows when it writes a request.
pub(crate) struct Writer<'a> {
    pub(crate) model: Option<&'a str>,
    pub(crate) tools: &'a ToolCache,
    pub(crate) dialect: &'a dyn Dialect,
}

impl Writer<'_> {
    /// Checks the request and writes its body. The order of the checks decides which error a program sees.
    pub(crate) fn write(&self, request: &ChatRequest) -> Result<RequestBody> {
        let options = &request.options;
        options.validate()?;
        let stored = stored_conversation(options).is_some();
        let mut fields = options::fields(options, self.model)?;
        let entries = request.messages.entries();
        // The service has the calls of a stored conversation, and its ids count.
        let entries = if stored {
            entries.into()
        } else {
            unique_call_ids(entries)
        };
        let mut input = input::write(&entries, stored, self.dialect)?;
        if input.is_empty() {
            let text = "Messages are required for chat completions";
            return Err(Error::new(ErrorKind::ChatClientInvalidRequest, text));
        }
        if self.dialect.needs_model() && !has_model(&fields) {
            let text = "model must be a non-empty string";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        if let Some(instructions) = &options.instructions {
            add_instructions(instructions, stored, &mut fields, &mut input);
        }
        let open = options.extra.get("tools");
        let mut tools = tools::write(
            &options.tools,
            tools::has_search(open),
            self.tools,
            self.dialect,
        )?;
        tools.extend(tool_list(open, Some(self.dialect))?);
        options::add_choice(&mut fields, options, !tools.is_empty())?;
        add_format(options, &mut fields)?;
        let mut body = RequestBody {
            fields,
            tools,
            input,
        };
        add_extra_body(options, &mut body)?;
        options::check_conversation(&body.fields)?;
        // The client reads the answer in this form, so nothing else can choose it.
        let streamed = request.delivery == Delivery::Streamed;
        body.fields.insert("stream".to_owned(), streamed.into());
        self.dialect.finish(&mut body, request)?;
        Ok(body)
    }
}

pub(crate) fn has_model(fields: &JsonMap) -> bool {
    not_empty(fields.get("model").and_then(Value::as_str)).is_some()
}

/// The open option `extra_body`: each of its fields takes the place of the one that the client wrote.
fn add_extra_body(options: &ChatOptions, body: &mut RequestBody) -> Result<()> {
    let mut more = match options.extra.get("extra_body") {
        None | Some(Value::Null) => return Ok(()),
        Some(Value::Object(more)) => more.clone(),
        Some(_) => return Err(wrong("extra_body must be a mapping.")),
    };
    if let Some(tools) = more.remove("tools") {
        body.tools = tool_list(Some(&tools), None)?;
    }
    match more.remove("input") {
        None => {}
        Some(Value::Array(input)) => body.input = input,
        // For the service a text is one message of the user.
        Some(Value::String(text)) => {
            let message = Item::new("message").with("role", "user");
            body.input = vec![message.with("content", text).into()];
        }
        Some(_) => return Err(wrong("input must be a list or a text.")),
    }
    body.fields.extend(more);
    Ok(())
}

/// Tools that are in the form of the service already. A dialect can still change them.
pub(crate) fn tool_list(
    tools: Option<&Value>,
    dialect: Option<&dyn Dialect>,
) -> Result<Vec<JsonText>> {
    let write = |tool: &Value| match (tool, dialect) {
        (Value::Object(tool), Some(dialect)) => JsonText::new(&dialect.service_tool(tool.clone())?),
        _ => JsonText::new(tool),
    };
    match tools {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(tools)) => tools.iter().map(write).collect(),
        Some(_) => Err(wrong("tools must be a list.")),
    }
}

fn add_format(options: &ChatOptions, fields: &mut JsonMap) -> Result<()> {
    let format = match (
        &options.response_format,
        options.extra.get("response_format"),
    ) {
        (Some(format), _) => Some(format::typed(format)?),
        (None, None | Some(Value::Null)) => None,
        (None, Some(Value::Object(format))) => Some(format::open(format)?),
        (None, Some(_)) => return Err(wrong("response_format must be a mapping.")),
    };
    let mut text = format::write(fields.remove("text"), format)?;
    if let Some(verbosity) = fields.remove("verbosity") {
        let text = text.get_or_insert_default();
        text.insert("verbosity".to_owned(), verbosity);
    }
    if let Some(text) = text.filter(|text| !text.is_empty()) {
        fields.insert("text".to_owned(), text.into());
    }
    Ok(())
}

/// A text is the field `instructions`. Parts can have marks for the cache, and only a message can have parts.
fn add_instructions(
    instructions: &Instructions,
    stored: bool,
    fields: &mut JsonMap,
    input: &mut Vec<Value>,
) {
    let parts = match instructions {
        _ if instructions.is_empty() => return,
        Instructions::Text(text) => {
            fields.insert("instructions".to_owned(), text.as_str().into());
            return;
        }
        Instructions::Parts(parts) => parts,
    };
    // The service would keep a message in its conversation, and each request would add one more.
    let texts = parts
        .iter()
        .map(|part| part.as_str().or_else(|| part.get("text")?.as_str()));
    if stored && let Some(texts) = texts.collect::<Option<Vec<_>>>() {
        fields.insert("instructions".to_owned(), texts.join("\n").into());
        return;
    }
    let part = |part: &Value| match part {
        Value::String(text) => Item::new("input_text").with("text", text.as_str()).into(),
        part => part.clone(),
    };
    let content: Vec<_> = parts.iter().map(part).collect();
    let message = Item::new("message")
        .with("role", "developer")
        .with("content", content);
    input.insert(0, message.into());
}
