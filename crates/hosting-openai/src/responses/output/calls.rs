//! Items about functions: the thoughts before a call, the call, its result, and the question to a person.

use agent_framework_core::types::{
    ApprovalRequest, ApprovalResponse, Arguments, Content, ContentKind, FunctionCall,
    FunctionResult, MergeMode, ReasoningContent,
};
use agent_framework_hosting::new_id;
use serde_json::{Value, json};

use super::Writer;
use super::message::message_status;
use super::parts::{arguments_text, own, result_output};

pub(super) struct OpenReasoning {
    index: usize,
    id: String,
    /// The id of the provider.
    given: Option<String>,
    text: String,
    has_part: bool,
    protected: Option<String>,
}

pub(super) struct OpenCall {
    index: usize,
    id: String,
    /// The `call_id` as the provider gave it. It can be empty.
    given: String,
    /// The id of the framework: two calls without a `call_id` differ in it.
    call: Option<String>,
    call_id: String,
    name: String,
    arguments: String,
    status: Option<String>,
}

impl OpenCall {
    /// Whether the arguments are a whole object, so no other piece can come. The end of a call has no sign of its own.
    pub(super) fn looks_complete(&self) -> bool {
        let text = self.arguments.trim_end();
        text.is_empty() || (text.ends_with('}') && serde_json::from_str::<Value>(text).is_ok())
    }

    fn json(&self, arguments: &str, status: &str) -> Value {
        json!({
            "id": self.id,
            "type": "function_call",
            "call_id": self.call_id,
            "name": self.name,
            "arguments": arguments,
            "status": status,
        })
    }
}

fn or_new(id: Option<&str>, prefix: &str) -> String {
    let id = id.filter(|id| !id.is_empty());
    id.map_or_else(|| new_id(prefix), str::to_owned)
}

impl Writer {
    pub(super) fn think(&mut self, content: &Content, reasoning: &ReasoningContent) {
        let id = reasoning.id.as_deref().filter(|id| !id.is_empty());
        let goes_on = !self.whole
            && self.reasoning.as_ref().is_some_and(
                |open| !matches!((open.given.as_deref(), id), (Some(old), Some(new)) if old != new),
            );
        if !goes_on {
            self.make_room();
            let item_id = or_new(id, "rs");
            let index = self.begin(json!({
                "id": item_id, "type": "reasoning", "summary": [], "status": "in_progress",
            }));
            self.reasoning = Some(OpenReasoning {
                index,
                id: item_id,
                given: id.map(str::to_owned),
                text: String::new(),
                has_part: false,
                protected: None,
            });
        }
        let Some(open) = &mut self.reasoning else {
            return;
        };
        if let Some(data) = reasoning
            .protected_data
            .as_ref()
            .filter(|data| !data.is_empty())
        {
            open.protected = Some(data.clone());
        }
        let text = reasoning.text.as_deref().unwrap_or_default();
        // A snapshot repeats the text that the reader has. One that differs comes too late: the events can only add.
        let text = match content.merge_mode {
            Some(MergeMode::Replace) => text.strip_prefix(open.text.as_str()).unwrap_or_default(),
            _ => text,
        };
        if text.is_empty() {
            return;
        }
        let place = [
            ("item_id", json!(open.id)),
            ("output_index", json!(open.index)),
            ("content_index", json!(0)),
        ];
        if !open.has_part {
            open.has_part = true;
            self.events.push("response.content_part.added", || {
                let [id, output, content] = place.clone();
                let part = json!({"type": "reasoning_text", "text": ""});
                [id, output, content, ("part", part)]
            });
        }
        open.text.push_str(text);
        self.events.push("response.reasoning_text.delta", || {
            let [id, output, content] = place;
            [id, output, content, ("delta", json!(text))]
        });
    }

    pub(super) fn close_reasoning(&mut self) {
        let Some(open) = self.reasoning.take() else {
            return;
        };
        let mut item = json!({
            "id": open.id,
            "type": "reasoning",
            "summary": [],
            "status": message_status(&self.closing),
        });
        if open.has_part {
            let part = json!({"type": "reasoning_text", "text": open.text});
            let place = || {
                [
                    ("item_id", json!(open.id)),
                    ("output_index", json!(open.index)),
                    ("content_index", json!(0)),
                ]
            };
            self.events.push("response.reasoning_text.done", || {
                let [id, output, content] = place();
                [id, output, content, ("text", json!(open.text))]
            });
            self.events.push("response.content_part.done", || {
                let [id, output, content] = place();
                [id, output, content, ("part", part.clone())]
            });
            set(&mut item, "content", json!([part]));
        }
        if let Some(data) = open.protected {
            set(&mut item, "encrypted_content", Value::from(data));
        }
        self.finish(open.index, item);
    }

    /// A call, or a piece of one. Pieces have the same `call_id`; a piece without one belongs to the last call.
    pub(super) fn call(&mut self, content: &Content, call: &FunctionCall) {
        let is_other = |open: &OpenCall| matches!((&open.call, &call.id), (Some(old), Some(new)) if old != new);
        let position = if self.whole {
            None
        } else {
            let same_id = |open: &OpenCall| !call.call_id.is_empty() && open.given == call.call_id;
            let last = self.calls.len().checked_sub(1);
            let last = last.filter(|_| {
                let open = self.calls.last();
                open.is_some_and(|open| call.call_id.is_empty() || open.given.is_empty())
            });
            self.calls.iter().rposition(same_id).or(last)
        };
        let position =
            position.filter(|place| self.calls.get(*place).is_some_and(|open| !is_other(open)));
        let position = position.unwrap_or_else(|| {
            self.close_message();
            self.close_reasoning();
            let open = OpenCall {
                index: 0,
                id: or_new(own(content, "item_id", "fc_id"), "fc"),
                given: call.call_id.clone(),
                call: call.id.clone(),
                call_id: or_new(Some(&call.call_id), "call"),
                name: or_tool(&call.name),
                arguments: String::new(),
                status: None,
            };
            let index = self.begin(open.json("", "in_progress"));
            self.calls.push(OpenCall { index, ..open });
            self.calls.len() - 1
        });
        let Some(open) = self.calls.get_mut(position) else {
            return;
        };
        if call.status.is_some() {
            open.status.clone_from(&call.status);
        }
        let text = arguments_text(call.arguments.as_ref());
        let is_snapshot = content.merge_mode == Some(MergeMode::Replace)
            || matches!(call.arguments, Some(Arguments::Map(_)));
        let known = if is_snapshot {
            open.arguments.as_str()
        } else {
            ""
        };
        let delta = text.strip_prefix(known).unwrap_or_default();
        if !delta.is_empty() {
            open.arguments.push_str(delta);
            self.events
                .push("response.function_call_arguments.delta", || {
                    [
                        ("item_id", json!(open.id)),
                        ("output_index", json!(open.index)),
                        ("delta", json!(delta)),
                    ]
                });
        }
    }

    pub(super) fn close_calls(&mut self, which: impl Fn(&OpenCall) -> bool) {
        for call in self
            .calls
            .extract_if(.., |call| which(call))
            .collect::<Vec<_>>()
        {
            self.events
                .push("response.function_call_arguments.done", || {
                    [
                        ("item_id", json!(call.id)),
                        ("output_index", json!(call.index)),
                        ("name", json!(call.name)),
                        ("arguments", json!(call.arguments)),
                    ]
                });
            let status = message_status(call.status.as_deref().unwrap_or(&self.closing));
            let item = call.json(&call.arguments, status);
            self.finish(call.index, item);
        }
    }

    pub(super) fn result(&mut self, content: &Content, result: &FunctionResult) {
        self.close_calls(|call| call.given == result.call_id);
        let item = json!({
            "id": or_new(own(content, "item_id", "item_id"), "fcout"),
            "type": "function_call_output",
            "call_id": or_new(Some(&result.call_id), "call"),
            "output": result_output(result),
            "status": message_status(&self.closing),
        });
        self.put(item);
    }

    /// The question whether a call may run. The API has it only for tools of an MCP server, so a function looks like one.
    /// An argument that the program sets has a text in place of its value.
    pub(super) fn ask(&mut self, content: &Content, request: &ApprovalRequest) {
        let shown = content.shown_call();
        let shown = shown.as_deref().unwrap_or(&request.function_call);
        let call = match &shown.kind {
            ContentKind::FunctionCall(call) => (
                call.server_name.as_deref(),
                call.name.as_str(),
                call.arguments.as_ref(),
            ),
            ContentKind::McpCall(call) => (
                call.server_name.as_deref(),
                call.tool_name.as_str(),
                call.arguments.as_ref(),
            ),
            _ => (None, "", None),
        };
        let (server, name, arguments) = call;
        let server = server.filter(|name| !name.is_empty());
        let item = json!({
            "id": or_new(Some(&request.id), "approval"),
            "type": "mcp_approval_request",
            "server_label": server.unwrap_or("agent_framework"),
            "name": or_tool(name),
            // A person reads them, so nothing is an empty object as in the documents of the API.
            "arguments": or_empty(arguments_text(arguments)),
        });
        self.put(item);
    }

    pub(super) fn decision(&mut self, response: &ApprovalResponse) {
        let item = json!({
            "id": or_new(Some(&response.id), "approval"),
            "type": "mcp_approval_response",
            "approval_request_id": response.id,
            "approve": response.approved,
        });
        self.put(item);
    }
}

fn or_empty(arguments: String) -> String {
    if arguments.trim().is_empty() {
        "{}".to_owned()
    } else {
        arguments
    }
}

/// The API needs a name.
pub(super) fn or_tool(name: &str) -> String {
    if name.is_empty() { "tool" } else { name }.to_owned()
}

fn set(item: &mut Value, key: &str, value: Value) {
    if let Some(fields) = item.as_object_mut() {
        fields.insert(key.to_owned(), value);
    }
}
