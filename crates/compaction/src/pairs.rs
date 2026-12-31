//! Which result answers which call of a local function, one by one.
//!
//! This is stricter than a link between messages: a call id can come back, and the first result then belongs to the first call.

use std::collections::{HashMap, HashSet, VecDeque};

use agent_framework_core::types::{Content, Message};
use serde_json::Value;

use crate::strategy::CONSUMED_KEY;

/// The mark on a result when a person refused the call.
const REJECTED_KEY: &str = "_approval_rejection_result";

/// The place of a content: the message, and the content in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ContentPlace {
    /// The place of the message.
    pub message: usize,
    /// The place in the contents of the message.
    pub content: usize,
}

/// A call and its result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallPair {
    /// The call.
    pub call: ContentPlace,
    /// The result.
    pub result: ContentPlace,
}

/// Finds the result of each function call. Each call has one result at most.
///
/// A result with an id of its own needs a call with the same id. Every other result takes the oldest open call with its call id.
#[must_use]
pub fn call_result_pairs(messages: &[&Message]) -> Vec<CallPair> {
    let mut by_call_id: HashMap<&str, VecDeque<ContentPlace>> = HashMap::new();
    let mut by_item: HashMap<(&str, &str), VecDeque<ContentPlace>> = HashMap::new();
    let mut closed = HashSet::new();
    let mut pairs = Vec::new();
    for (message, contents) in messages.iter().enumerate() {
        for (content, item) in contents.contents.iter().enumerate() {
            let place = ContentPlace { message, content };
            if let Some(call) = item
                .as_function_call()
                .filter(|call| !call.call_id.is_empty())
            {
                by_call_id
                    .entry(&call.call_id)
                    .or_default()
                    .push_back(place);
                if let Some(id) = call.id.as_deref().filter(|id| !id.is_empty()) {
                    by_item
                        .entry((id, &call.call_id))
                        .or_default()
                        .push_back(place);
                }
                continue;
            }
            let Some(result) = item.as_function_result() else {
                continue;
            };
            let open = match result.id.as_deref() {
                Some(id) => by_item.get_mut(&(id, result.call_id.as_str())),
                None => by_call_id.get_mut(result.call_id.as_str()),
            };
            let mut open = open
                .into_iter()
                .flat_map(|open| std::iter::from_fn(|| open.pop_front()));
            if let Some(call) = open.find(|call| !closed.contains(call)) {
                closed.insert(call);
                pairs.push(CallPair {
                    call,
                    result: place,
                });
            }
        }
    }
    pairs
}

/// The content at a place.
pub(crate) fn content_at<'a>(messages: &[&'a Message], place: ContentPlace) -> Option<&'a Content> {
    messages.get(place.message)?.contents.get(place.content)
}

/// True when the tool did its work: it did not fail, and nobody refused the call.
pub(crate) fn is_success(result: &Content) -> bool {
    result
        .as_function_result()
        .is_some_and(|result| result.exception.is_none())
        && result.additional_properties.get(REJECTED_KEY) != Some(&Value::Bool(true))
}

/// The calls of a tool that ended well, with their results. A call that asked for compaction before counts too.
#[must_use]
pub(crate) fn completed_calls(messages: &[&Message], tool: &str) -> Vec<CallPair> {
    let is_tool = |place| {
        let call = content_at(messages, place).and_then(Content::as_function_call);
        call.is_some_and(|call| call.name == tool)
    };
    let mut pairs = call_result_pairs(messages);
    pairs.retain(|pair| {
        is_tool(pair.call) && content_at(messages, pair.result).is_some_and(is_success)
    });
    pairs
}

/// The calls of a tool that ended well and did not start a compaction yet.
#[must_use]
pub fn new_requests(messages: &[&Message], tool: &str) -> Vec<CallPair> {
    let mut pairs = completed_calls(messages, tool);
    pairs.retain(|pair| !content_at(messages, pair.call).is_some_and(is_consumed));
    pairs
}

/// True when this call started a compaction already.
pub(crate) fn is_consumed(call: &Content) -> bool {
    call.additional_properties.get(CONSUMED_KEY) == Some(&Value::Bool(true))
}
