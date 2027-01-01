//! The body of a request.

use std::fmt;

use agent_framework_core::transcript::{Entry, unique_call_ids};
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Message, Result, Role};
use agent_framework_core::{ChatOptions, ChatRequest, Delivery, Instructions, Tool};
use serde::{Serialize, Serializer};
use serde_json::{Value, json};

use super::tools::Functions;
use super::{CompletionDialect, messages, options, tools, turns};
use crate::request::{JsonText, has_model, tool_list, write_body, wrong};

/// The body of a request before it is written.
///
/// It is written as one JSON object with `fields`, `tools` and `messages`.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct CompletionBody {
    /// All fields besides the two lists.
    pub fields: JsonMap,
    /// The tools, already as JSON text. The field is left out without any tool.
    pub tools: Vec<JsonText>,
    /// The messages.
    pub messages: Vec<Value>,
}

/// The body can hold data of people, so only names and sizes are shown.
impl fmt::Debug for CompletionBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let fields: Vec<_> = self.fields.keys().collect();
        f.debug_struct("CompletionBody")
            .field("fields", &fields)
            .field("tools", &self.tools)
            .field("messages", &self.messages.len())
            .finish()
    }
}

impl CompletionBody {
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

impl Serialize for CompletionBody {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let messages = ("messages", self.messages.as_slice());
        write_body(serializer, &self.fields, &self.tools, messages)
    }
}

/// What one client knows when it writes a request.
pub(super) struct Writer<'a> {
    pub(super) model: Option<&'a str>,
    pub(super) functions: &'a Functions,
    pub(super) dialect: &'a dyn CompletionDialect,
    pub(super) has_web_search: bool,
    /// The service has a field for the allowed tools. Then all tools go out, and the prompt cache stays valid.
    pub(super) has_tool_list: bool,
}

impl Writer<'_> {
    /// Checks the request and writes its body. The order of the checks decides which error a program sees.
    pub(super) fn write(&self, request: &ChatRequest) -> Result<CompletionBody> {
        let options = &request.options;
        options.validate()?;
        if options.continuation_token.is_some() {
            return Err(wrong(
                "The Chat Completions API cannot continue an answer, so it takes no continuation token.",
            ));
        }
        let messages = match options.extra.get("messages") {
            Some(Value::Array(messages)) => messages.clone(),
            None | Some(Value::Null) => self.messages(request)?,
            Some(_) => return Err(wrong("messages must be a list.")),
        };
        if messages.is_empty() {
            return Err(wrong("Messages are required for chat completions"));
        }
        let mut fields = options::fields(options, self.model);
        if self.dialect.needs_model() && !has_model(&fields) {
            let text = "model must be a non-empty string";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        let tools = self.add_tools(options, &mut fields)?;
        options::add_format(options, &mut fields)?;
        let mut body = CompletionBody {
            fields,
            tools,
            messages,
        };
        add_extra_body(options, &mut body)?;
        let streamed = request.delivery == Delivery::Streamed;
        ask_for_stream(&mut body.fields, streamed);
        self.dialect.finish(&mut body, request)?;
        let choices = body.fields.get("n").and_then(Value::as_u64);
        if streamed && choices.is_some_and(|choices| choices > 1) {
            // The pieces of all choices would become one text.
            return Err(wrong(
                "A stream has one answer, so `n` must be 1. Ask for a whole answer to get several choices.",
            ));
        }
        Ok(body)
    }

    /// The tools, and the choice between them.
    fn add_tools(&self, options: &ChatOptions, fields: &mut JsonMap) -> Result<Vec<JsonText>> {
        let allowed = options.allowed_tools();
        // The search on the web is no tool in this API, so no list can name it.
        let is_sent =
            |tool: &&Tool| allowed.has(tool) || self.has_tool_list && !tools::is_web_search(tool);
        let (mut tools, search) = tools::write(
            options.tools.iter().filter(is_sent),
            self.functions,
            self.dialect,
            self.has_web_search,
        )?;
        let mut open = options.extra.get("tools").cloned();
        let is_allowed = |tool: &Value| tool.as_object().is_none_or(|tool| allowed.has_json(tool));
        if let Some(Value::Array(open)) = &mut open
            && !self.has_tool_list
        {
            open.retain(is_allowed);
        }
        tools.extend(tool_list(open.as_ref(), None)?);
        if let Some(search) = search {
            fields.insert("web_search_options".to_owned(), search.into());
        }
        let listed = (self.has_tool_list && allowed.is_limited()).then(|| {
            let own = options.tools.iter();
            let own = own.filter(|tool| allowed.has(tool) && !tools::is_web_search(tool));
            let open = open
                .as_ref()
                .and_then(Value::as_array)
                .into_iter()
                .flatten();
            let open = open.filter_map(Value::as_object);
            let open = open.filter(|tool| allowed.has_json(tool));
            let listed = own.map(tools::named).chain(open.map(tools::named_json));
            listed.collect::<Vec<_>>()
        });
        allowed.check(listed.as_ref().map_or(tools.is_empty(), Vec::is_empty))?;
        let choice = options.tool_choice.as_ref();
        options::add_choice(fields, choice, listed, !tools.is_empty());
        Ok(tools)
    }

    /// The instructions and the messages that the model sees.
    fn messages(&self, request: &ChatRequest) -> Result<Vec<Value>> {
        let entries = unique_call_ids(request.messages.entries());
        let seen: Vec<&Entry> = entries
            .iter()
            .filter(|entry| !entry.is_excluded())
            .collect();
        let mut out = Vec::with_capacity(seen.len() + 1);
        let mut write = |message: &Message, is_cached| {
            let written = messages::write(message, is_cached, self.dialect)?;
            for message in written {
                turns::add(&mut out, message, self.dialect.reasoning_field());
            }
            Ok::<_, Error>(())
        };
        let instructions = match &request.options.instructions {
            Some(instructions) => Some(instructions.clone()),
            None => open_instructions(request.options.extra.get("instructions"))?,
        };
        let instructions = instruction_messages(instructions.as_ref());
        let mut texts = instructions.into_iter().peekable();
        let mut seen = seen.into_iter().peekable();
        // An instruction that is at the start of the conversation already is not sent a second time.
        while let Some(entry) = seen.next_if(|entry| {
            entry.message.role == Role::SYSTEM
                && texts
                    .next_if(|text| is_same(text, &entry.message))
                    .is_some()
        }) {
            write(&entry.message, entry.marks.cache_point)?;
        }
        for message in texts {
            write(&message, false)?;
        }
        for entry in seen {
            write(&entry.message, entry.marks.cache_point)?;
        }
        Ok(out)
    }
}

fn is_same(instruction: &Message, message: &Message) -> bool {
    instruction.text() == message.text()
}

/// Instructions that the program gave as an open option. The service has no such field.
fn open_instructions(instructions: Option<&Value>) -> Result<Option<Instructions>> {
    match instructions {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(Instructions::Text(text.clone()))),
        Some(Value::Array(parts)) => Ok(Some(Instructions::Parts(parts.clone()))),
        Some(_) => Err(wrong("instructions must be a text or a list.")),
    }
}

/// Instructions as messages of the system. Texts give one message each. Parts can have marks for the cache, so they stay together.
fn instruction_messages(instructions: Option<&Instructions>) -> Vec<Message> {
    let texts: Vec<&str> = match instructions {
        None => return Vec::new(),
        Some(Instructions::Text(text)) => vec![text],
        Some(Instructions::Parts(parts)) => {
            let texts = parts.iter().map(Value::as_str).collect::<Option<_>>();
            let Some(texts) = texts else {
                let contents = parts.iter().filter_map(messages::instruction_part);
                return vec![Message::new(Role::SYSTEM, contents.collect())];
            };
            texts
        }
    };
    let texts = texts.into_iter().filter(|text| !text.trim().is_empty());
    texts.map(Message::system).collect()
}

/// The client reads the answer in one form, so nothing else can choose it.
fn ask_for_stream(fields: &mut JsonMap, streamed: bool) {
    fields.insert("stream".to_owned(), streamed.into());
    if !streamed {
        // The service refuses it for a whole answer.
        fields.remove("stream_options");
        return;
    }
    let options = fields
        .entry("stream_options")
        .or_insert_with(|| json!({"include_usage": true}));
    if let Value::Object(options) = options {
        options.entry("include_usage").or_insert(Value::Bool(true));
    }
}

/// The open option `extra_body`: each of its fields takes the place of the one that the client wrote.
fn add_extra_body(options: &ChatOptions, body: &mut CompletionBody) -> Result<()> {
    let mut more = match options.extra.get("extra_body") {
        None | Some(Value::Null) => return Ok(()),
        Some(Value::Object(more)) => more.clone(),
        Some(_) => return Err(wrong("extra_body must be a mapping.")),
    };
    if let Some(tools) = more.remove("tools") {
        body.tools = tool_list(Some(&tools), None)?;
    }
    match more.remove("messages") {
        None => {}
        Some(Value::Array(messages)) => body.messages = messages,
        Some(_) => return Err(wrong("messages must be a list.")),
    }
    body.fields.extend(more);
    Ok(())
}
