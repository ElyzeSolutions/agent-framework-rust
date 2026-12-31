//! Calls of tools and their results.

use std::collections::BTreeMap;

use agent_framework_core::types::{
    Arguments, Content, FunctionCall, JsonMap, McpCall, Message, Role, SearchCall, SearchResult,
    ShellCall, ShellOutput, ShellResult,
};
use serde_json::{Map, Value, json};

use super::{computer, filled, needed, needed_object, objects, text};
use crate::clean::PRIVATE;
use crate::failure::{Failure, Result};
use crate::output::{MCP_APPROVAL_ID, text::text_of};

fn owned(item: &JsonMap, key: &str) -> Option<String> {
    text(item, key).map(str::to_owned)
}

fn number(item: &JsonMap, key: &str) -> Option<i64> {
    item.get(key)?.as_i64()
}

/// The message for an item of a tool. `None`: no tool has such an item.
pub(super) fn message(kind: &str, item: &JsonMap) -> Result<Option<Message>> {
    let assistant = |content| Ok(Some(Message::new(Role::ASSISTANT, vec![content])));
    let tool = |content| Ok(Some(Message::tool(vec![content])));
    match kind {
        "function_call" => assistant(function_call(item)?),
        "function_call_output" => tool(function_result(item)?),
        "code_interpreter_call" => {
            assistant(Content::code_interpreter_call(needed(item, "id")?, vec![]))
        }
        "image_generation_call" => assistant(Content::image_generation_call(needed(item, "id")?)),
        "shell_call" => assistant(shell_call(item, "commands")?),
        "local_shell_call" => assistant(shell_call(item, "command")?),
        "shell_call_output" => tool(shell_result(item)?),
        "local_shell_call_output" => {
            let output = ShellOutput {
                stdout: Some(needed(item, "output")?.to_owned()),
                ..ShellOutput::default()
            };
            tool(Content::shell_result(
                needed(item, "id")?,
                vec![output.into()],
            ))
        }
        "file_search_call" | "web_search_call" => search(kind, item).map(Some),
        "computer_call" => assistant(computer::call(item)?),
        "computer_call_output" => tool(computer::result(item)?),
        "custom_tool_call" => {
            let arguments = needed(item, "input")?;
            assistant(told_call(
                item,
                needed(item, "name")?,
                arguments.to_owned(),
            )?)
        }
        "custom_tool_call_output" => {
            let (id, output) = (needed(item, "call_id")?, text_of(item.get("output")));
            tool(if id.starts_with("mcp_") {
                Content::mcp_result(id, output)
            } else {
                Content::function_result(id, output)
            })
        }
        "apply_patch_call" => {
            let operation = text_of(item.get("operation"));
            assistant(told_call(item, "apply_patch", operation)?)
        }
        "apply_patch_call_output" => {
            let output = text_of(item.get("output"));
            tool(Content::function_result(needed(item, "call_id")?, output))
        }
        _ => Ok(None),
    }
}

/// A call that nobody runs here. It only tells what the service did.
fn told_call(item: &JsonMap, name: &str, arguments: String) -> Result<Content> {
    let mut call = FunctionCall::new(needed(item, "call_id")?, name, arguments);
    call.informational_only = true;
    call.hosted = true;
    Ok(call.into())
}

fn function_call(item: &JsonMap) -> Result<Content> {
    let arguments = needed(item, "arguments")?;
    let mut call = FunctionCall::new(needed(item, "call_id")?, needed(item, "name")?, arguments);
    call.status = owned(item, "status");
    let status = call.status.clone();
    let mut content = Content::from(call);
    if let Some(id) = text(item, "id") {
        content = content
            .with_property("openai", json!({"item_id": id}))
            .with_property("fc_id", id);
    }
    Ok(match status {
        Some(status) => content.with_property("status", status),
        None => content,
    })
}

fn function_result(item: &JsonMap) -> Result<Content> {
    let id = text(item, "call_id");
    let id =
        id.ok_or_else(|| Failure::broken("Function call output item is missing a call_id."))?;
    let mut content = Content::function_result(id, text_of(item.get("output")));
    if let Some(result) = content.as_function_result_mut() {
        result.status = owned(item, "status");
    }
    Ok(match filled(item, "id") {
        Some(id) => content
            .with_property("openai", json!({"item_id": id}))
            .with_property("item_id", id),
        None => content,
    })
}

/// A call at an MCP server, and its result when it has one. `answered` has the id of the agent for the question that allowed it.
pub(super) fn mcp_call(
    item: &JsonMap,
    answered: &BTreeMap<String, String>,
) -> Result<Vec<Content>> {
    let id = needed(item, "id")?;
    let question = filled(item, "approval_request_id").and_then(|question| {
        let notes = item.get(PRIVATE).and_then(Value::as_object);
        let saved = notes.and_then(|notes| filled(notes, MCP_APPROVAL_ID));
        saved.or_else(|| answered.get(question).map(String::as_str))
    });
    let mut call: Content = McpCall {
        call_id: id.to_owned(),
        arguments: Some(needed(item, "arguments")?.into()),
        tool_name: needed(item, "name")?.to_owned(),
        server_name: Some(needed(item, "server_label")?.to_owned()),
    }
    .into();
    if let Some(question) = question {
        call = call.with_property("approval_request_id", question);
    }
    let mut contents = vec![call];
    if let Some(output) = item.get("output").filter(|output| !output.is_null()) {
        contents.push(Content::mcp_result(id, output.clone()));
    }
    Ok(contents)
}

fn shell_call(item: &JsonMap, commands: &str) -> Result<Content> {
    let action = needed_object(item, "action")?;
    let commands = action.get(commands).and_then(Value::as_array);
    let commands = commands.into_iter().flatten().filter_map(Value::as_str);
    Ok(ShellCall {
        call_id: owned(item, "call_id"),
        commands: Some(commands.map(str::to_owned).collect()),
        timeout_ms: number(action, "timeout_ms"),
        max_output_length: number(action, "max_output_length"),
        status: owned(item, "status"),
    }
    .into())
}

fn shell_result(item: &JsonMap) -> Result<Content> {
    let outputs = objects(item, "output")?.map(|output| {
        let output = output?;
        let outcome = needed_object(output, "outcome")?;
        let kind = text(outcome, "type");
        let is_exit = kind == Some("exit");
        let written = |key: &str| Some(text(output, key).unwrap_or_default().to_owned());
        let output = ShellOutput {
            stdout: written("stdout"),
            stderr: written("stderr"),
            exit_code: number(outcome, "exit_code").filter(|_| is_exit),
            timed_out: (is_exit || kind == Some("timeout")).then_some(!is_exit),
        };
        Ok(output.into())
    });
    Ok(ShellResult {
        call_id: owned(item, "call_id"),
        outputs: Some(outputs.collect::<Result<_>>()?),
        max_output_length: number(item, "max_output_length"),
    }
    .into())
}

/// A search is one item, and a call and a result for the agent.
fn search(kind: &str, item: &JsonMap) -> Result<Message> {
    let id = needed(item, "id")?;
    let status = owned(item, "status");
    let (tool, arguments, result) = if kind == "file_search_call" {
        let queries = item.get("queries").cloned().unwrap_or_default();
        let mut result = Map::new();
        if let Some(found) = item.get("results") {
            result.insert("results".to_owned(), found.clone());
        }
        let arguments = Map::from_iter([("queries".to_owned(), queries)]);
        ("file_search", Some(arguments), Value::Object(result))
    } else {
        let action = item.get("action").cloned().unwrap_or_default();
        let arguments = action.as_object().cloned();
        ("web_search", arguments, json!({"action": action}))
    };
    let call = SearchCall {
        call_id: id.to_owned(),
        tool_name: tool.to_owned(),
        arguments: arguments.map(Arguments::Map),
        status: status.clone(),
    };
    let result = SearchResult {
        call_id: id.to_owned(),
        tool_name: tool.to_owned(),
        result: Some(result),
        status,
        ..SearchResult::default()
    };
    Ok(Message::new(
        Role::ASSISTANT,
        vec![call.into(), result.into()],
    ))
}
