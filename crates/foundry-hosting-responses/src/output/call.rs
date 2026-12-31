//! Calls of tools, and their results.

use agent_framework_core::types::{Content, FunctionCall, FunctionResult, McpCall, McpResult};
use serde_json::{Map, Value, json};

use super::text::{arguments_text, mcp_output, text_of};
use super::{Open, Output, fields, join};
use crate::failure::Result;

/// On an item: which question of the agent allowed this call.
pub(crate) const MCP_APPROVAL_ID: &str = "agent_framework_mcp_approval_id";

/// The property of a call that has its question.
pub(crate) const QUESTION: &str = "approval_request_id";

/// The id of the agent for the question that allowed a call at an MCP server.
pub(crate) fn native_question(content: &Content) -> Option<&str> {
    let mut raw = content.raw.all::<Value>();
    let given = raw.find_map(|raw| raw.get(QUESTION)?.as_str());
    let given = given.filter(|id| !id.is_empty());
    let property = || content.additional_properties.get(QUESTION)?.as_str();
    given.or_else(property)
}

/// A call that can still get arguments.
#[derive(Debug)]
pub(super) struct OpenCall {
    index: usize,
    id: String,
    call_id: String,
    /// The framework id. Two calls can have the same `call_id`.
    own: Option<String>,
    name: String,
    arguments: String,
}

/// A call that the provider makes at an MCP server.
#[derive(Debug)]
pub(super) struct OpenMcp {
    index: usize,
    id: String,
    key: String,
    server: String,
    name: String,
    arguments: String,
    /// The id of the question at the agent and at the caller.
    question: Option<(String, String)>,
}

impl OpenCall {
    fn to_item(&self, status: &str) -> [(&'static str, Value); 6] {
        [
            ("type", json!("function_call")),
            ("id", json!(self.id)),
            ("call_id", json!(self.call_id)),
            ("name", json!(self.name)),
            ("arguments", json!(self.arguments)),
            ("status", json!(status)),
        ]
    }
}

impl OpenMcp {
    fn to_item(&self, status: &str, output: Option<String>) -> Map<String, Value> {
        let mut item = fields([
            ("type", json!("mcp_call")),
            ("id", json!(self.id)),
            ("server_label", json!(self.server)),
            ("name", json!(self.name)),
            ("arguments", json!(self.arguments)),
            ("status", json!(status)),
        ]);
        if let Some(output) = output {
            item.insert("output".to_owned(), Value::String(output));
        }
        if let Some((_, id)) = &self.question {
            item.insert("approval_request_id".to_owned(), json!(id));
        }
        item
    }
}

impl Output {
    pub(super) fn call(&mut self, content: &Content, call: &FunctionCall) -> Result<()> {
        let is_told = self.calls.get(&call.call_id) == Some(&call.name);
        if content.user_input_request && call.arguments.is_none() && is_told {
            // The agent says again that the caller must run this tool.
            return Ok(());
        }
        let is_same = |open: &OpenCall| {
            let is_other = open.own.is_some() && call.id.is_some() && open.own != call.id;
            open.call_id == call.call_id && !is_other
        };
        let mut open = match self.open.take() {
            Some(Open::Call(open)) if is_same(&open) => open,
            other => {
                self.open = other;
                self.close(false);
                self.begin_call(call)
            }
        };
        let text = arguments_text(call.arguments.as_ref());
        let joined = join(&mut open.arguments, &text, content.merge_mode);
        let place = [
            ("item_id", json!(open.id)),
            ("output_index", json!(open.index)),
        ];
        self.open = Some(Open::Call(open));
        let new = joined?;
        if !new.is_empty() {
            self.answer
                .event("response.function_call_arguments.delta", || {
                    let [item, output] = place;
                    [item, output, ("delta", Value::String(new))]
                });
        }
        Ok(())
    }

    fn begin_call(&mut self, call: &FunctionCall) -> OpenCall {
        let mut open = OpenCall {
            index: 0,
            id: self.answer.new_id("fc"),
            call_id: call.call_id.clone(),
            own: call.id.clone(),
            name: call.name.clone(),
            arguments: String::new(),
        };
        open.index = self.answer.begin(fields(open.to_item("in_progress")));
        self.calls.insert(call.call_id.clone(), call.name.clone());
        open
    }

    pub(super) fn close_call(&mut self, open: &OpenCall) {
        self.answer
            .event("response.function_call_arguments.done", || {
                [
                    ("item_id", json!(open.id)),
                    ("output_index", json!(open.index)),
                    ("name", json!(open.name)),
                    ("arguments", json!(open.arguments)),
                ]
            });
        let item = fields(open.to_item("completed"));
        self.answer.finish(open.index, item, Map::new());
    }

    pub(super) fn result(&mut self, content: &Content, result: &FunctionResult) {
        self.close(false);
        let notes = &mut self.answer.notes;
        self.sources.add_result(content, result, notes);
        // The reason of a failure is only for the log.
        let output = text_of(result.result.as_ref());
        let id = self.answer.new_id("fco");
        let item = |status: &str| {
            fields([
                ("type", json!("function_call_output")),
                ("id", json!(id)),
                ("call_id", json!(result.call_id)),
                ("output", json!(output)),
                ("status", json!(status)),
            ])
        };
        let index = self.answer.begin(item("in_progress"));
        self.answer.finish(index, item("completed"), Map::new());
        self.calls.remove(&result.call_id);
    }

    pub(super) fn mcp_call(&mut self, content: &Content, call: &McpCall) -> Result<()> {
        let server = call.server_name.as_deref().filter(|name| !name.is_empty());
        let server = server.unwrap_or("default");
        let key = if call.call_id.is_empty() {
            format!("{server}::{}", call.tool_name)
        } else {
            call.call_id.clone()
        };
        let mut open = match self.open.take() {
            Some(Open::Mcp(open)) if open.key == key => open,
            other => {
                self.open = other;
                self.close(false);
                self.begin_mcp(content, call, server, key)
            }
        };
        let text = arguments_text(call.arguments.as_ref());
        let joined = join(&mut open.arguments, &text, content.merge_mode);
        let place = [
            ("item_id", json!(open.id)),
            ("output_index", json!(open.index)),
        ];
        self.open = Some(Open::Mcp(open));
        let new = joined?;
        if !new.is_empty() {
            self.answer.event("response.mcp_call_arguments.delta", || {
                let [item, output] = place;
                [item, output, ("delta", Value::String(new))]
            });
        }
        Ok(())
    }

    fn begin_mcp(
        &mut self,
        content: &Content,
        call: &McpCall,
        server: &str,
        key: String,
    ) -> OpenMcp {
        let id = call.call_id.trim();
        let mut open = OpenMcp {
            index: 0,
            id: if id.is_empty() {
                self.answer.new_id("mcp")
            } else {
                id.to_owned()
            },
            key,
            server: server.to_owned(),
            name: call.tool_name.clone(),
            arguments: String::new(),
            question: self.question_of(content),
        };
        open.index = self.answer.begin(open.to_item("in_progress", None));
        open
    }

    /// The question that allowed a call. The id of the agent never goes to the caller, only the one that the caller got.
    fn question_of(&self, content: &Content) -> Option<(String, String)> {
        let id = native_question(content)?;
        let public = self.question_ids.get(id)?;
        Some((id.to_owned(), public.clone()))
    }

    pub(super) fn close_mcp(&mut self, open: &OpenMcp, output: Option<String>) {
        let place = || {
            [
                ("item_id", json!(open.id)),
                ("output_index", json!(open.index)),
            ]
        };
        self.answer.event("response.mcp_call_arguments.done", || {
            let [item, index] = place();
            [item, index, ("arguments", json!(open.arguments))]
        });
        self.answer.event("response.mcp_call.completed", place);
        let question = open.question.iter();
        let notes = question.map(|(id, _)| (MCP_APPROVAL_ID.to_owned(), json!(id)));
        let notes = notes.collect();
        let item = open.to_item("completed", output);
        self.answer.finish(open.index, item, notes);
    }

    pub(super) fn mcp_result(&mut self, result: &McpResult) {
        let output = mcp_output(result.output.as_ref());
        match self.open.take() {
            Some(Open::Mcp(open)) if open.id == result.call_id => {
                self.message_id = None;
                self.close_mcp(&open, Some(output));
            }
            other => {
                self.open = other;
                self.close(false);
                let item = fields([
                    ("type", json!("custom_tool_call_output")),
                    ("id", json!(self.answer.new_id("ctco"))),
                    ("call_id", json!(result.call_id)),
                    ("output", Value::String(output)),
                ]);
                self.answer.put(item, Map::new());
            }
        }
    }
}
