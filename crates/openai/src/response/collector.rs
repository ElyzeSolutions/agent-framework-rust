//! Joins all updates of a stream into the final answer.

use std::collections::HashMap;

use agent_framework_core::types::{
    Arguments, ChatResponse, ChatResponseJoiner, ChatResponseUpdate, Content, ContentKind, JsonMap,
    MergeMode, Message, Result, get_property,
};
use serde_json::Value;

use super::citations::{add_search_addresses, add_search_documents};
use super::computer::close_computer_calls;
use super::contents_of;
use super::json::{Fields, arguments};
use super::text::{add_logprobs, is_refusal};

/// Takes a copy of each update.
#[derive(Default)]
pub(super) struct Collector {
    joiner: ChatResponseJoiner,
    /// The probabilities of the tokens, one entry for each message. The joiner keeps only those of the first piece of a text.
    logprobs: Vec<Logprobs>,
}

/// The probabilities of the tokens of one message, one list for each part of its text.
#[derive(Default)]
struct Logprobs {
    lists: Vec<Vec<Value>>,
    places: HashMap<String, usize>,
}

impl Collector {
    pub(super) fn add(&mut self, update: &ChatResponseUpdate) -> Result<()> {
        self.joiner.push(update.clone())?;
        // The joiner decides which message is the open one.
        let messages = self.joiner.response().messages.len();
        self.logprobs.resize_with(messages, Logprobs::default);
        if let Some(logprobs) = self.logprobs.last_mut() {
            let texts = update.contents.iter();
            texts.for_each(|content| logprobs.add(content));
        }
        Ok(())
    }

    /// Gives the answer. `addresses` are the documents that Azure AI Search found.
    pub(super) fn finish(self, addresses: &[Option<String>]) -> Result<ChatResponse> {
        // A message without contents goes away in the next step, and so do its probabilities.
        let messages = self.joiner.response().messages.iter();
        let logprobs: Vec<_> = messages
            .zip(self.logprobs)
            .filter_map(|(message, logprobs)| (!message.contents.is_empty()).then_some(logprobs))
            .collect();
        let mut response = self.joiner.finish()?;
        let messages = &mut response.messages;
        for (message, logprobs) in messages.iter_mut().zip(logprobs) {
            logprobs.write(message);
        }
        add_search_addresses(messages, addresses);
        add_search_documents(messages);
        close_computer_calls(contents_of(messages));
        complete_mcp_calls(messages);
        Ok(response)
    }
}

impl Logprobs {
    fn add(&mut self, content: &Content) {
        let props = &content.additional_properties;
        let list = get_property(props, "openai", "logprobs").and_then(Value::as_array);
        let Some(list) = list.filter(|list| !list.is_empty() && content.as_text().is_some()) else {
            return;
        };
        let part = get_property(props, "core", "stream_part_id").and_then(Value::as_str);
        let part = part.unwrap_or_default();
        let place = self.places.get(part).copied().unwrap_or(self.lists.len());
        if let Some(known) = self.lists.get_mut(place) {
            // The end of a text has all its tokens again.
            if content.merge_mode == Some(MergeMode::Replace) {
                known.clear();
            }
            known.extend_from_slice(list);
        } else {
            self.places.insert(part.to_owned(), place);
            self.lists.push(list.clone());
        }
    }

    /// Writes all probabilities of a message to its first text.
    fn write(self, message: &mut Message) {
        let all: Vec<_> = self.lists.into_iter().flatten().collect();
        let mut texts = message.contents.iter_mut();
        let first = texts.find(|content| content.as_text().is_some() && !is_refusal(content));
        if let Some(content) = first.filter(|_| !all.is_empty()) {
            add_logprobs(content, Some(&Value::Array(all)));
        }
    }
}

/// Gives each call of an MCP tool its arguments. At the start of the call the service often sends none, and only the finished item
/// has them.
fn complete_mcp_calls(messages: &mut [Message]) {
    let mut finished = HashMap::new();
    for content in messages.iter().flat_map(|message| &message.contents) {
        if let ContentKind::McpResult(result) = &content.kind {
            let item = content.raw.get::<Value>();
            let asked = item.and_then(|item| arguments(item.field("arguments")));
            // Calls without an id cannot be told apart.
            if let Some(asked) = asked.filter(|_| !result.call_id.is_empty()) {
                finished.insert(result.call_id.clone(), asked);
            }
        }
    }
    for content in contents_of(messages) {
        if let ContentKind::McpCall(call) = &mut content.kind
            && call.arguments.as_ref().is_none_or(is_blank)
        {
            let asked = finished.remove(&call.call_id);
            call.arguments = asked.or(call.arguments.take());
        }
    }
}

fn is_blank(arguments: &Arguments) -> bool {
    match arguments {
        Arguments::Text(text) => text.is_empty(),
        Arguments::Map(map) => JsonMap::is_empty(map),
    }
}
