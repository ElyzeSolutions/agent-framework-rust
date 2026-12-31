//! Turns each output item into contents.
//!
//! A stream shows an item two times: when it starts and when it ends. Some items are complete only at the end, for example a shell
//! command. Others must show at the start, for example a search that takes long.

use std::collections::HashSet;
use std::sync::Arc;

use agent_framework_core::types::{Content, MergeMode, Result};
use serde_json::Value;

use super::computer::{computer_call, computer_result};
use super::hook::AnswerHook;
use super::json::Fields;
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

    /// An item of a stream when it starts. The parser itself keeps the start of a function call.
    pub(super) fn started(&mut self, item: &Arc<Value>) -> Vec<Content> {
        match item.kind() {
            "reasoning" => started_reasoning(item),
            "function_call_output" => self.new_result(item),
            "code_interpreter_call" => calls::code_interpreter(item, Some(MergeMode::Append)),
            "web_search_call" | "file_search_call" => vec![calls::search_call(item)],
            "mcp_approval_request" => vec![calls::approval_request(item)],
            "mcp_call" => vec![calls::mcp_call(item)],
            _ => Vec::new(),
        }
    }

    /// An item of a stream when it ends. The parser itself reads a message, and it leaves out a call whose arguments came before.
    pub(super) fn ended(&mut self, item: &Arc<Value>) -> Result<Vec<Content>> {
        Ok(match item.kind() {
            "reasoning" => ended_reasoning(item).into_iter().collect(),
            "function_call_output" => self.new_result(item),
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
            "message" | "mcp_approval_request" => Vec::new(),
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
            kind => {
                let contents = self.hook.as_ref().map(|hook| hook.unknown_item(item));
                if contents.is_none() {
                    tracing::debug!(kind, "an output item of an unknown type is left out");
                }
                contents.unwrap_or_default()
            }
        })
    }

    /// A result that is not out yet. An item that is not finished does not count.
    fn new_result(&mut self, item: &Arc<Value>) -> Vec<Content> {
        let result = function_result(item);
        let is_new = |id: String| self.results.insert(id);
        result
            .filter(|_| item.name("id").is_none_or(is_new))
            .into_iter()
            .collect()
    }
}
