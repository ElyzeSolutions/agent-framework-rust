//! What all tests of this crate use.

mod fake;
mod place;

use agent_framework_core::Run;
use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Result};
use agent_framework_github_copilot::GitHubCopilotAgent;
use futures_util::StreamExt;
use serde_json::{Value, json};

pub use fake::{FakeCopilot, Step, program};

/// An event of a conversation.
pub fn event(kind: &str, data: &Value) -> Value {
    json!({ "type": kind, "data": data })
}

/// The same event from an agent that works for the main one.
pub fn inner(mut event: Value) -> Value {
    event["agentId"] = "sub-agent".into();
    event
}

/// A part of the text of the message `message-1`.
pub fn delta(text: &str) -> Value {
    delta_of("message-1", text)
}

pub fn delta_of(message: &str, text: &str) -> Value {
    event(
        "assistant.message_delta",
        &json!({ "messageId": message, "deltaContent": text }),
    )
}

/// A whole message.
pub fn message(text: &str) -> Value {
    message_of("message-1", text)
}

pub fn message_of(message: &str, text: &str) -> Value {
    event(
        "assistant.message",
        &json!({ "messageId": message, "content": text }),
    )
}

/// The end of the answer.
pub fn idle() -> Value {
    event("session.idle", &json!({}))
}

pub fn error(text: &str) -> Value {
    event(
        "session.error",
        &json!({ "errorType": "query", "message": text }),
    )
}

pub fn starts(call: &str, tool: &str, arguments: &Value) -> Value {
    let data = json!({ "toolCallId": call, "toolName": tool, "arguments": arguments });
    event("tool.execution_start", &data)
}

pub fn completes(call: &str, output: &str) -> Value {
    let data = json!({ "toolCallId": call, "success": true, "result": { "content": output } });
    event("tool.execution_complete", &data)
}

/// Copilot calls a tool of the framework. The call has the id of the question with `call-` before it.
pub fn calls(id: &str, tool: &str, arguments: &Value) -> Value {
    let data = json!({
        "requestId": id,
        "sessionId": "ignored",
        "toolCallId": format!("call-{id}"),
        "toolName": tool,
        "arguments": arguments,
    });
    event("external_tool.requested", &data)
}

/// Copilot asks whether it may do something.
pub fn asks(id: &str, request: &Value) -> Value {
    event(
        "permission.requested",
        &json!({ "requestId": id, "permissionRequest": request }),
    )
}

/// A question about a command.
pub fn shell(call: &str, commands: &[&str]) -> Value {
    let list = commands.iter();
    let list = list.map(|name| json!({ "identifier": name, "readOnly": true }));
    json!({
        "kind": "shell",
        "toolCallId": call,
        "fullCommandText": commands.join(" && "),
        "commands": list.collect::<Vec<_>>(),
        "canOfferSessionApproval": true,
        "hasWriteFileRedirection": false,
        "intention": "run commands",
        "possiblePaths": [],
        "possibleUrls": [],
    })
}

/// A question about a tool of the framework.
pub fn own_tool(call: &str, tool: &str, arguments: &Value) -> Value {
    json!({
        "kind": "custom-tool",
        "toolCallId": call,
        "toolName": tool,
        "toolDescription": "",
        "args": arguments,
    })
}

/// Reads a run as a stream. The result has the parts and the answer.
pub async fn stream(
    run: Run<'_, GitHubCopilotAgent>,
) -> Result<(Vec<AgentResponseUpdate>, AgentResponse)> {
    let mut stream = run.stream();
    let mut parts = Vec::new();
    while let Some(part) = stream.next().await {
        parts.push(part?);
    }
    Ok((parts, stream.finish().await?))
}

/// Runs in one of the two ways, for the tests that check both.
pub async fn run(run: Run<'_, GitHubCopilotAgent>, is_streamed: bool) -> Result<AgentResponse> {
    if is_streamed {
        stream(run).await.map(|(_, answer)| answer)
    } else {
        run.await
    }
}

/// The names of all tools of a conversation.
pub fn tool_names(options: &Value) -> Vec<String> {
    let tools = options["tools"]["definitions"].as_array().unwrap().iter();
    tools
        .map(|tool| tool["name"].as_str().unwrap().to_owned())
        .collect()
}
