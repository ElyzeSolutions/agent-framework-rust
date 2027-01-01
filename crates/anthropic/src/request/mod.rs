//! Turns messages and options into the body of a request.
//!
//! The same input gives the same bytes: the prompt cache of the service counts from the start of the request.
//!
//! Marks for the prompt cache come from three places: a block of structured instructions with `cache_control`, the property
//! `cache_control` of a content or of a tool in the namespace `anthropic`, and the mark `cache_point` of a message.
//!
//! An option that the framework does not know goes into the body as it is, for example `thinking`, `container` with skills,
//! `service_tier`, `output_config` or `context_management`. Names of beta features are in the open option `additional_beta_flags`.

mod calls;
mod contents;
mod hosted;
mod item;
mod marks;
mod messages;
mod options;
mod reasoning;
mod schema;
mod tools;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use agent_framework_core::transcript::unique_call_ids;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Message, Result};
use agent_framework_core::{ChatOptions, ChatRequest, Instructions};
use serde::ser::{Serialize, SerializeMap, Serializer};
use serde_json::Value;

pub(crate) use calls::EDITOR_RESULT;
pub use hosted::{HostedMcpServer, code_interpreter, shell, web_search, web_search_version};
pub(crate) use item::wrong;
pub(crate) use tools::{has_tool, shell_name};

use item::{Item, not_empty};

/// The beta feature behind servers of the MCP connector.
pub(crate) const MCP_BETA: &str = "mcp-client-2025-04-04";

/// The body of a request before it is written.
///
/// It is written as one JSON object with `fields`, `tools` and `messages`.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct RequestBody {
    /// All fields besides the two lists.
    pub fields: JsonMap,
    /// The tools. The field is left out without any tool.
    pub tools: Vec<Value>,
    /// The messages.
    pub messages: Vec<Value>,
    /// The names of the beta features that the request uses. They go into a header, and at Amazon Bedrock into the body.
    pub betas: BTreeSet<String>,
}

/// The body can hold data of people and the token of an MCP server, so only names and sizes are shown.
impl fmt::Debug for RequestBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let fields: Vec<_> = self.fields.keys().collect();
        f.debug_struct("RequestBody")
            .field("fields", &fields)
            .field("tools", &self.tools.len())
            .field("messages", &self.messages.len())
            .field("betas", &self.betas)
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
        Ok(serde_json::to_value(self)?)
    }

    /// The model that the request names.
    #[must_use]
    pub fn model(&self) -> Option<&str> {
        self.fields.get("model").and_then(Value::as_str)
    }

    /// Adds the paused messages of the service, so that it goes on. `false`: it would not see again all that it wrote. With
    /// `has_loss` it sent more than these messages have.
    pub(crate) fn go_on(&mut self, paused: &[Message], has_loss: bool) -> bool {
        let more = messages::continuation(paused, has_loss);
        let can_go_on = more.is_some();
        self.messages.extend(more.into_iter().flatten());
        can_go_on
    }
}

/// The long list `messages` is the last field, and the fields are in alphabetical order.
impl Serialize for RequestBody {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let fields: BTreeMap<_, _> = self.fields.iter().collect();
        let mut map = serializer.serialize_map(None)?;
        for (key, value) in fields {
            if key != "messages" && (key != "tools" || self.tools.is_empty()) {
                map.serialize_entry(key, value)?;
            }
        }
        if !self.tools.is_empty() {
            map.serialize_entry("tools", &self.tools)?;
        }
        map.serialize_entry("messages", &self.messages)?;
        map.end()
    }
}

/// What one client knows when it writes a request.
pub(crate) struct Writer<'a> {
    pub(crate) model: Option<&'a str>,
    pub(crate) betas: &'a [String],
}

impl Writer<'_> {
    /// Checks the request and writes its body. The order of the checks decides which error a program sees.
    pub(crate) fn write(&self, request: &ChatRequest) -> Result<RequestBody> {
        let options = &request.options;
        options.validate()?;
        let mut fields = options::fields(options, self.model);
        let written = messages::write(&unique_call_ids(request.messages.entries()))?;
        add_system(options, written.system, &mut fields)?;
        if !fields.contains_key("model") {
            let text = "model must be a non-empty string";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        let mut messages = written.messages;
        if messages.is_empty() {
            return Err(wrong("Messages are required for chat completions"));
        }
        let mut betas = options::betas(options, self.betas)?;
        let tools = tools::write(options)?;
        if let Some(choice) = tools::choice(options, &tools) {
            fields.insert("tool_choice".to_owned(), choice);
        }
        if !tools.mcp_servers.is_empty() {
            betas.insert(MCP_BETA.to_owned());
            fields.insert("mcp_servers".to_owned(), tools.mcp_servers.into());
        }
        options::add_format(options, &mut fields)?;
        let system = fields.get("system").map_or(0, marks::count);
        let whole = usize::from(fields.contains_key(marks::CACHE_CONTROL));
        let elsewhere = tools.marks + system + whole;
        marks::add(&mut messages, &written.cache_points, elsewhere);
        let mut body = RequestBody {
            fields,
            tools: tools.tools,
            messages,
            betas,
        };
        add_extra_body(options, &mut body)?;
        Ok(body)
    }
}

/// The instructions and the first message of the system become the field `system`.
fn add_system(options: &ChatOptions, first: Option<String>, fields: &mut JsonMap) -> Result<()> {
    let texts = |parts: &[Value]| -> Option<Vec<String>> {
        let text = |part: &Value| part.as_str().map(str::to_owned);
        parts.iter().map(text).collect()
    };
    let own = match &options.instructions {
        None => None,
        Some(Instructions::Text(text)) => Some(text.clone()),
        Some(Instructions::Parts(parts)) => match texts(parts) {
            Some(texts) => Some(texts.join("\n\n")),
            None if first.is_some() => {
                let text = "structured Anthropic instructions cannot be combined with a leading system message.";
                return Err(Error::new(ErrorKind::InvalidValue, text));
            }
            None => {
                // A mark for the prompt cache needs a block.
                let block = |part: &Value| match part {
                    Value::String(text) => Item::new("text").with("text", text.as_str()).into(),
                    part => part.clone(),
                };
                let blocks: Vec<Value> = parts.iter().map(block).collect();
                fields.insert("system".to_owned(), blocks.into());
                return Ok(());
            }
        },
    };
    if own.is_none() && first.is_none() {
        return Ok(());
    }
    let all: Vec<_> = [own, first].into_iter().flatten().collect();
    let all: Vec<_> = all
        .iter()
        .filter_map(|text| not_empty(Some(text)))
        .collect();
    if !all.is_empty() {
        fields.insert("system".to_owned(), all.join("\n\n").into());
    }
    Ok(())
}

/// The open option `extra_body`: each of its fields takes the place of the one that the client wrote.
fn add_extra_body(options: &ChatOptions, body: &mut RequestBody) -> Result<()> {
    let mut more = match options.extra.get("extra_body") {
        None | Some(Value::Null) => return Ok(()),
        Some(Value::Object(more)) => more.clone(),
        Some(_) => return Err(wrong("extra_body must be a mapping.")),
    };
    // How the answer comes is the choice of the caller, and the client must read it.
    more.remove("stream");
    for (key, list) in [("tools", &mut body.tools), ("messages", &mut body.messages)] {
        match more.remove(key) {
            None => {}
            Some(Value::Array(items)) => *list = items,
            Some(_) => return Err(wrong(format!("{key} must be a list."))),
        }
    }
    body.fields.extend(more);
    Ok(())
}
