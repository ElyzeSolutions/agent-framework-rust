//! Turns each output item into contents.
//!
//! A stream shows an item two times: when it starts and when it ends. Some items are complete only at the end, for example a shell
//! command. Others must show at the start, for example a search that takes long.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use agent_framework_core::types::{Content, ContentKind, MergeMode, OtherContent, Result};
use serde_json::{Value, json};

use super::computer::{computer_call, computer_result};
use super::hook::AnswerHook;
use super::json::{Fields, raw};
use super::results::function_result;
use super::shell::shell;
use super::text::{ended_reasoning, started_reasoning, whole_message, whole_reasoning};
use super::{AnswerContext, calls};

/// Reads the items of one answer.
#[derive(Default)]
pub(super) struct Items {
    local_shell: Option<String>,
    hook: Option<Arc<dyn AnswerHook>>,
    /// The search for tools that waits for its result. The service gives both no `call_id` when it searches itself.
    search: Option<String>,
    /// The results that are out already, by the id of the item.
    results: HashSet<String>,
    /// The same results by the place of the item and its call, and whether the item had an id. A service can leave the id out.
    places: HashMap<(Option<i64>, String), bool>,
}

impl Items {
    pub(super) fn new(context: &AnswerContext) -> Self {
        Self {
            local_shell: context.local_shell.clone(),
            hook: context.hook.clone(),
            ..Self::default()
        }
    }

    /// True for the name of the tool that runs shell commands here.
    pub(super) fn is_local_shell(&self, name: &str) -> bool {
        self.local_shell.as_deref() == Some(name)
    }

    /// An item of a whole answer.
    pub(super) fn whole(&mut self, item: &Arc<Value>) -> Result<Vec<Content>> {
        Ok(match item.kind() {
            "message" => whole_message(item).collect(),
            "reasoning" => whole_reasoning(item),
            "function_call" => vec![calls::function_call(item, self.local_shell.as_deref())],
            "function_call_output" => function_result(item).into_iter().collect(),
            "code_interpreter_call" => calls::code_interpreter(item, None),
            "web_search_call" | "file_search_call" => {
                vec![calls::search_call(item), calls::search_result(item)]
            }
            "mcp_approval_request" => vec![calls::approval_request(item)],
            "mcp_call" => {
                let result = item.field("output").map(|_| calls::mcp_result(item));
                [calls::mcp_call(item)].into_iter().chain(result).collect()
            }
            _ => self.complete(item)?,
        })
    }

    /// An item of a stream when it starts. The parser itself keeps the start of a function call. `place` is the number of the item.
    pub(super) fn started(&mut self, item: &Arc<Value>, place: Option<i64>) -> Vec<Content> {
        match item.kind() {
            "reasoning" => started_reasoning(item),
            "function_call_output" => self.new_result(item, place),
            "code_interpreter_call" => calls::code_interpreter(item, Some(MergeMode::Append)),
            "web_search_call" | "file_search_call" => vec![calls::search_call(item)],
            "mcp_approval_request" => vec![calls::approval_request(item)],
            "mcp_call" => vec![calls::mcp_call(item)],
            _ => Vec::new(),
        }
    }

    /// An item of a stream when it ends. The parser itself reads a message, and it leaves out a call whose arguments came before.
    pub(super) fn ended(&mut self, item: &Arc<Value>, place: Option<i64>) -> Result<Vec<Content>> {
        Ok(match item.kind() {
            "reasoning" => ended_reasoning(item).into_iter().collect(),
            "function_call_output" => self.new_result(item, place),
            "code_interpreter_call" => calls::code_interpreter(item, Some(MergeMode::Replace)),
            "web_search_call" | "file_search_call" => vec![calls::search_result(item)],
            "mcp_call" => vec![calls::mcp_result(item)],
            // It takes the place of a call without arguments that is out already.
            "function_call" => {
                let call = calls::function_call(item, self.local_shell.as_deref());
                let is_whole = item.filled("call_id").is_some() && item.filled("name").is_some();
                let call = is_whole.then(|| call.with_merge_mode(MergeMode::Replace));
                call.into_iter().collect()
            }
            // The parser puts what a search of Azure found into the citations. Its call stays away too, because the service takes no call
            // back without its output.
            "message"
            | "mcp_approval_request"
            | "azure_ai_search_call"
            | "azure_ai_search_call_output" => Vec::new(),
            _ => self.complete(item)?,
        })
    }

    /// An item that has a meaning only when it is complete.
    fn complete(&mut self, item: &Arc<Value>) -> Result<Vec<Content>> {
        Ok(match item.kind() {
            "computer_call" => vec![computer_call(item)?],
            "computer_call_output" => vec![computer_result(item)?],
            "shell_call" | "local_shell_call" | "shell_call_output" => {
                shell(item, self.local_shell.as_deref())
            }
            "image_generation_call" => calls::image_generation(item).into(),
            "custom_tool_call" => vec![calls::hosted_call(item)],
            "tool_search_call" => {
                let call = calls::hosted_call(item);
                self.search = call.as_function_call().map(|call| call.call_id.clone());
                vec![call]
            }
            "tool_search_output" => {
                let call_id = item.name("call_id").or_else(|| self.search.take());
                let call_id = call_id.unwrap_or_else(|| item.item_or_call_id());
                vec![calls::found_tools(item, call_id)]
            }
            _ => {
                let contents = self.hook.as_ref().map(|hook| hook.unknown_item(item));
                let contents = contents.filter(|contents| !contents.is_empty());
                contents.unwrap_or_else(|| unknown(item).into_iter().collect())
            }
        })
    }

    /// A result that is not out yet. An item that is not finished does not count.
    fn new_result(&mut self, item: &Arc<Value>, place: Option<i64>) -> Vec<Content> {
        let Some(result) = function_result(item) else {
            return Vec::new();
        };
        let id = item.name("id");
        let place = (place, item.name("call_id").unwrap_or_default());
        // Two items with ids are the same only when the ids are. When one side has none, the place decides.
        let known = self.places.get(&place);
        let is_known = known.is_some_and(|had_id| !had_id || id.is_none())
            || id.as_ref().is_some_and(|id| self.results.contains(id));
        self.places.insert(place, id.is_some());
        self.results.extend(id);
        if is_known { Vec::new() } else { vec![result] }
    }
}

/// An item that nobody knows keeps its place in the answer. The next request sends it back as it came.
///
/// The item is in the property `openai.item`, because its own fields could have a special meaning in a content.
fn unknown(item: &Arc<Value>) -> Option<Content> {
    let kind = item.kind();
    if !item.is_object() {
        tracing::debug!("something in the output is not an item");
        return None;
    }
    tracing::debug!(kind, "an output item of an unknown type");
    let mut content = Content::from(OtherContent {
        type_name: unknown_name(kind),
        ..OtherContent::default()
    })
    .with_property("openai", json!({"item": **item}));
    content.raw = raw(item);
    Some(content)
}

/// The name of the type for a content. A saved content must never look like one that the framework knows.
pub(super) fn unknown_name(kind: &str) -> String {
    let read = serde_json::from_value::<Content>(json!({"type": kind}));
    match read {
        _ if kind.is_empty() => "openai_item".to_owned(),
        Ok(content) if matches!(content.kind, ContentKind::Other(_)) => kind.to_owned(),
        _ => format!("openai_{kind}"),
    }
}
