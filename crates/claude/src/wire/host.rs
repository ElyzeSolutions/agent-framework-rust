//! Answers what Claude Code asks this process.

use std::collections::BTreeMap;

use agent_framework_core::types::JsonMap;
use serde_json::{Value, json};

use crate::callbacks::{Hook, PermissionAnswer, PermissionCallback, PermissionQuestion};
use crate::tools::{TOOLS_SERVER, ToolServer};

/// The functions of this process that Claude Code can call.
pub(crate) struct Host {
    pub(crate) tools: ToolServer,
    pub(crate) hooks: Vec<Hook>,
    pub(crate) permissions: Option<PermissionCallback>,
}

impl Host {
    /// The hooks as the first message tells them. The name of a hook is its place in the list.
    pub(crate) fn hooks_json(&self) -> Value {
        let mut events: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
        for (place, hook) in self.hooks.iter().enumerate() {
            let mut matcher = json!({ "matcher": hook.matcher, "hookCallbackIds": [name(place)] });
            if let (Some(timeout), Some(matcher)) = (hook.timeout, matcher.as_object_mut()) {
                matcher.insert("timeout".to_owned(), timeout.as_secs_f64().into());
            }
            events.entry(&hook.event).or_default().push(matcher);
        }
        if events.is_empty() {
            Value::Null
        } else {
            json!(events)
        }
    }

    /// The error is for Claude Code. It never holds a value of this process.
    pub(super) async fn answer(&self, mut request: JsonMap) -> Result<Value, String> {
        let kind = take_text(&mut request, "subtype").unwrap_or_default();
        match kind.as_str() {
            "can_use_tool" => self.permission(request).await,
            "hook_callback" => {
                let id = take_text(&mut request, "callback_id").unwrap_or_default();
                let mut hooks = self.hooks.iter().enumerate();
                let hook = hooks.find(|(place, _)| name(*place) == id);
                let (_, hook) = hook.ok_or("No hook callback found for this ID")?;
                let input = take_map(&mut request, "input");
                let output = (hook.call)(input).await;
                output
                    .map(Value::from)
                    .map_err(|error| error.message().to_owned())
            }
            "mcp_message" => {
                let server = take_text(&mut request, "server_name").unwrap_or_default();
                let message = take_map(&mut request, "message");
                let answer = if server == TOOLS_SERVER {
                    self.tools.answer(message).await
                } else {
                    let error = json!({ "code": -32601, "message": "Server not found" });
                    json!({ "jsonrpc": "2.0", "id": message.get("id"), "error": error })
                };
                Ok(json!({ "mcp_response": answer }))
            }
            _ => Err("Unsupported control request subtype".to_owned()),
        }
    }

    async fn permission(&self, mut request: JsonMap) -> Result<Value, String> {
        let Some(decide) = &self.permissions else {
            return Err("canUseTool callback is not provided".to_owned());
        };
        let tool_name = take_text(&mut request, "tool_name").ok_or("The tool has no name")?;
        let forced = self.tools.forced(&tool_name);
        let question = PermissionQuestion {
            forced_arguments: forced.map(str::to_owned).collect(),
            tool_name,
            input: take_map(&mut request, "input"),
            tool_use_id: take_text(&mut request, "tool_use_id"),
            details: request,
        };
        let (name, original) = (question.tool_name.clone(), question.input.clone());
        let answer = decide(question).await;
        Ok(match answer.map_err(|error| error.message().to_owned())? {
            PermissionAnswer::Allow { input } => {
                json!({ "behavior": "allow", "updatedInput": input.unwrap_or(original) })
            }
            PermissionAnswer::Deny { message, interrupt } => {
                // The service refuses an empty text.
                let message = if message.trim().is_empty() {
                    format!("Permission to use {name} was denied.")
                } else {
                    message
                };
                let mut answer = json!({ "behavior": "deny", "message": message });
                if interrupt && let Some(answer) = answer.as_object_mut() {
                    answer.insert("interrupt".to_owned(), true.into());
                }
                answer
            }
        })
    }
}

fn name(place: usize) -> String {
    format!("hook_{place}")
}

pub(crate) fn take_text(map: &mut JsonMap, name: &str) -> Option<String> {
    match map.remove(name)? {
        Value::String(text) => Some(text),
        _ => None,
    }
}

pub(crate) fn take_map(map: &mut JsonMap, name: &str) -> JsonMap {
    match map.remove(name) {
        Some(Value::Object(map)) => map,
        _ => JsonMap::new(),
    }
}
