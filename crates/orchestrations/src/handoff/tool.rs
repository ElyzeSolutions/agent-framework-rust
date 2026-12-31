//! The tools with which an agent gives the conversation to another one.

use agent_framework_core::types::{AgentResponse, Content, JsonMap, Message};
use agent_framework_core::{Tool, ToolContext, ToolError};
use agent_framework_workflows::Memory;
use serde_json::{Value, json};

use super::executor::Talk;

/// The key in the result of the tool.
const RESULT_KEY: &str = "handoff_to";
const MAX_NAME: usize = 64;

/// The name of the tool that gives the conversation to this agent.
///
/// Model services refuse some characters, for example spaces, and names with more than 64 characters. So `_` replaces these characters,
/// and a long name is cut.
#[must_use]
pub fn handoff_tool_name(target_id: &str) -> String {
    let allowed = |letter: char| letter.is_ascii_alphanumeric() || matches!(letter, '_' | '-');
    let id = target_id.chars();
    let id = id.map(|letter| if allowed(letter) { letter } else { '_' });
    "handoff_to_".chars().chain(id).take(MAX_NAME).collect()
}

/// One call of such a tool.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct Called {
    call_id: String,
    /// The framework id. Two calls can have the same `call_id`.
    #[serde(default)]
    id: String,
    target: String,
}

/// Makes the tool. It ends the run of its agent.
///
/// The tool is behind all middleware of the agent and of its context providers. So a rule of the program can look at a handoff and refuse
/// it, as with each other tool.
pub(super) fn handoff_tool(target: &str, description: &str, memory: &Memory<Talk>) -> Tool {
    let (memory, name) = (memory.clone(), target.to_owned());
    let schema = json!({"type": "object", "properties": {}});
    let run = move |_: JsonMap, context: ToolContext| {
        let end = give(&memory, &name, context);
        std::future::ready(end)
    };
    Tool::with_schema(handoff_tool_name(target), description, schema, run)
}

fn give(
    memory: &Memory<Talk>,
    target: &str,
    context: ToolContext,
) -> Result<Vec<Content>, ToolError> {
    let ToolContext { id, call_id, .. } = context;
    if call_id.is_empty() {
        let text = "Generated handoff invocation is missing its function call ID.";
        return Err(ToolError::message(text));
    }
    let result = Content::text(json!({ RESULT_KEY: target }).to_string());
    let target = target.to_owned();
    memory.with(|talk| {
        talk.called.push(Called {
            call_id,
            id,
            target,
        });
    });
    Err(ToolError::EndRun(Some(vec![result])))
}

/// The agent that gets the conversation, and the message with the result of the tool.
///
/// Only a call that really ran counts, and only when its result is in the last message and still names the same agent. So the result of
/// another tool, or one that a middleware changed, never moves the conversation.
pub(super) fn requested<'a>(
    called: &[Called],
    answer: &'a AgentResponse,
) -> Option<(String, &'a Message)> {
    let last = answer.messages.last()?;
    let mut results = last.contents.iter().filter_map(Content::as_function_result);
    let target = results.find_map(|result| {
        let is_other = |one: &Called| {
            let own = result.id.as_ref();
            !one.id.is_empty() && own.is_some_and(|own| *own != one.id)
        };
        let same = called.iter().filter(|one| one.call_id == result.call_id);
        let mut same = same.filter(|one| !is_other(one));
        let (Some(call), None) = (same.next(), same.next()) else {
            return None;
        };
        let value: Value = serde_json::from_str(result.text()).ok()?;
        let named = value.get(RESULT_KEY).and_then(Value::as_str);
        (named == Some(&call.target)).then(|| call.target.clone())
    })?;
    Some((target, last))
}
