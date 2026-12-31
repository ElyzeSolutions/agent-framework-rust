//! Items about work that the provider did: code, pictures, tools of an MCP server, commands, and items that go through as they are.

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, CodeInterpreterResult, Content, ContentKind, ShellCall,
    ShellResult,
};
use agent_framework_hosting::new_id;
use serde_json::{Value, json};

use super::Writer;
use super::calls::or_tool;
use super::message::message_status;
use super::parts::{arguments_text, code_outputs, code_text, output_text, own, picture};

/// Work of the provider. The call and its result are one item, also when something else is between them.
pub(super) struct OpenWork {
    index: usize,
    id: String,
    family: Family,
    /// What links the call with its result. It can be empty.
    key: String,
    contents: Vec<Content>,
    has_result: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Code,
    Picture,
    Mcp,
    /// The item of the provider goes through as it is.
    Raw,
}

impl OpenWork {
    /// Whether the last part has come. Code and pictures can send more than one result.
    pub(super) fn has_ended(&self) -> bool {
        match self.family {
            Family::Code | Family::Picture => false,
            Family::Mcp => self.has_result,
            Family::Raw => {
                let item = self.contents.last().and_then(raw_item);
                let status = item.and_then(|(_, item)| item.get("status")?.as_str());
                !matches!(status, Some("in_progress" | "searching" | "queued"))
            }
        }
    }

    fn json(&self, status: &str) -> Value {
        let joined;
        let contents = if self.family == Family::Code && self.contents.len() > 1 {
            joined = join(self.contents.clone());
            &joined
        } else {
            &self.contents
        };
        let item = match self.family {
            Family::Code => code(contents),
            Family::Picture => drawing(contents),
            Family::Mcp => mcp(contents),
            Family::Raw => {
                let last = contents.last().and_then(raw_item);
                return last.map_or_default(|(_, item)| item.clone());
            }
        };
        let knows = match self.family {
            Family::Picture => ["in_progress", "completed", "failed", "failed"],
            _ => ["in_progress", "completed", "incomplete", "failed"],
        };
        let other = if self.family == Family::Picture {
            "failed"
        } else {
            "incomplete"
        };
        let status = if knows.contains(&status) {
            status
        } else {
            other
        };
        let mut item = item;
        if let Some(fields) = item.as_object_mut() {
            fields.insert("id".to_owned(), Value::from(self.id.as_str()));
            fields.insert("status".to_owned(), Value::from(status));
        }
        item
    }
}

/// Joins the pieces of a call and of its result as the framework does. Pieces that do not fit together stay apart.
fn join(contents: Vec<Content>) -> Vec<Content> {
    let update = AgentResponseUpdate {
        contents: contents.clone(),
        ..AgentResponseUpdate::default()
    };
    let Ok(joined) = AgentResponse::from_updates([update]) else {
        return contents;
    };
    let messages = joined.messages.into_iter();
    messages.flat_map(|message| message.contents).collect()
}

/// The item of the provider with its type and id.
fn raw_item(content: &Content) -> Option<(String, &Value)> {
    let mut items = content.raw.all::<Value>();
    items.find_map(|item| {
        let text = |key: &str| item.get(key)?.as_str().filter(|text| !text.is_empty());
        let id = text("id").or_else(|| text("call_id"))?;
        Some((format!("{} {id}", text("type")?), item))
    })
}

/// The family of a content, what links its parts, and whether it is a result.
fn link(content: &Content) -> Option<(Family, String, bool)> {
    let code_key = |call_id: Option<&str>| {
        let id = call_id.filter(|id| !id.is_empty());
        let id = id.or_else(|| own(content, "item_id", "item_id"));
        id.unwrap_or_default().to_owned()
    };
    let text = |id: Option<&String>| id.cloned().unwrap_or_default();
    Some(match &content.kind {
        ContentKind::CodeInterpreterCall(call) => {
            (Family::Code, code_key(call.call_id.as_deref()), false)
        }
        ContentKind::CodeInterpreterResult(result) => {
            (Family::Code, code_key(result.call_id.as_deref()), true)
        }
        ContentKind::ImageGenerationCall(call) => {
            (Family::Picture, text(call.image_id.as_ref()), false)
        }
        ContentKind::ImageGenerationResult(result) => {
            (Family::Picture, text(result.image_id.as_ref()), true)
        }
        ContentKind::McpCall(call) => (Family::Mcp, call.call_id.clone(), false),
        ContentKind::McpResult(result) => (Family::Mcp, result.call_id.clone(), true),
        _ => (Family::Raw, raw_item(content)?.0, false),
    })
}

fn code(contents: &[Content]) -> Value {
    let mut calls = contents.iter().filter_map(|content| match &content.kind {
        ContentKind::CodeInterpreterCall(call) => call.inputs.as_deref(),
        _ => None,
    });
    let mut results = contents.iter().filter_map(|content| match &content.kind {
        ContentKind::CodeInterpreterResult(CodeInterpreterResult { outputs, .. }) => {
            outputs.as_deref()
        }
        _ => None,
    });
    let container = contents
        .iter()
        .find_map(|content| own(content, "container_id", "container_id"));
    json!({
        "type": "code_interpreter_call",
        "code": code_text(calls.next_back()),
        "container_id": container.unwrap_or("agent_framework"),
        "outputs": code_outputs(results.next_back()),
    })
}

fn drawing(contents: &[Content]) -> Value {
    let mut pictures = contents.iter().filter_map(|content| match &content.kind {
        ContentKind::ImageGenerationResult(result) => picture(result.outputs.as_ref()?),
        _ => None,
    });
    json!({"type": "image_generation_call", "result": pictures.next_back()})
}

fn mcp(contents: &[Content]) -> Value {
    let call = contents
        .iter()
        .rev()
        .find_map(|content| match &content.kind {
            ContentKind::McpCall(call) => Some(call),
            _ => None,
        });
    let result = contents
        .iter()
        .rev()
        .find_map(|content| match &content.kind {
            ContentKind::McpResult(result) => Some(result),
            _ => None,
        });
    let server = call.and_then(|call| call.server_name.as_deref());
    json!({
        "type": "mcp_call",
        "server_label": server.filter(|name| !name.is_empty()).unwrap_or("default"),
        "name": or_tool(call.map_or("", |call| &call.tool_name)),
        "arguments": arguments_text(call.and_then(|call| call.arguments.as_ref())),
        "output": result.map(|result| output_text(result.output.as_ref())),
    })
}

impl Writer {
    /// Adds a part of work of the provider. `false`: the content is no such work.
    pub(super) fn work(&mut self, content: &Content) -> bool {
        let Some((family, key, is_result)) = link(content) else {
            return false;
        };
        let whole = self.whole;
        let fits = |work: &OpenWork| {
            // Without an id only a result can belong to an older part. In a whole answer each call is complete.
            let is_open = is_result && !work.has_result;
            work.family == family && work.key == key && (is_open || (!whole && !key.is_empty()))
        };
        if let Some(work) = self.works.iter_mut().rfind(|work| fits(work)) {
            work.has_result |= is_result;
            work.contents.push(content.clone());
            // The text before this piece and the text after it are two parts.
            self.close_part();
            return true;
        }
        self.make_room_beside_works();
        let own_id = own(content, "item_id", "item_id");
        let (id, prefix) = match family {
            Family::Code => (own_id, "ci"),
            Family::Picture => (Some(key.as_str()), "ig"),
            Family::Mcp | Family::Raw => (Some(key.as_str()), "mcp"),
        };
        let id = id.filter(|id| !id.is_empty());
        let mut work = OpenWork {
            index: 0,
            id: id.map_or_else(|| new_id(prefix), str::to_owned),
            family,
            key,
            contents: vec![content.clone()],
            has_result: is_result,
        };
        work.index = self.begin(work.json("in_progress"));
        self.works.push(work);
        true
    }

    /// The same as [`make_room`](Self::make_room), but a result can still come for the open work.
    fn make_room_beside_works(&mut self) {
        self.close_reasoning();
        self.close_message();
        self.close_calls(|_| true);
    }

    pub(super) fn close_works(&mut self, which: impl Fn(&OpenWork) -> bool) {
        for work in self
            .works
            .extract_if(.., |work| which(work))
            .collect::<Vec<_>>()
        {
            let item = work.json(&self.closing);
            self.finish(work.index, item);
        }
    }

    pub(super) fn shell_call(&mut self, content: &Content, call: &ShellCall) {
        let id = own(content, "item_id", "item_id");
        let item = json!({
            "id": id.map_or_else(|| new_id("shell"), str::to_owned),
            "type": "shell_call",
            "call_id": call_id(call.call_id.as_deref()),
            "action": {
                "commands": call.commands.as_deref().unwrap_or_default(),
                "timeout_ms": call.timeout_ms,
                "max_output_length": call.max_output_length,
            },
            "environment": {"type": "local"},
            "status": message_status(&self.closing),
        });
        self.put(item);
    }

    pub(super) fn shell_result(&mut self, content: &Content, result: &ShellResult) {
        let id = own(content, "item_id", "item_id");
        let outputs = result.outputs.as_deref().unwrap_or_default().iter();
        let outputs = outputs.filter_map(|output| {
            let ContentKind::ShellOutput(output) = &output.kind else {
                return None;
            };
            let outcome = if output.timed_out == Some(true) {
                json!({"type": "timeout"})
            } else {
                json!({"type": "exit", "exit_code": output.exit_code.unwrap_or(0)})
            };
            Some(json!({
                "stdout": output.stdout.as_deref().unwrap_or_default(),
                "stderr": output.stderr.as_deref().unwrap_or_default(),
                "outcome": outcome,
            }))
        });
        let item = json!({
            "id": id.map_or_else(|| new_id("shellout"), str::to_owned),
            "type": "shell_call_output",
            "call_id": call_id(result.call_id.as_deref()),
            "output": outputs.collect::<Vec<_>>(),
            "max_output_length": result.max_output_length,
            "status": message_status(&self.closing),
        });
        self.put(item);
    }
}

fn call_id(id: Option<&str>) -> String {
    let id = id.filter(|id| !id.is_empty());
    id.map_or_else(|| new_id("call"), str::to_owned)
}
