//! Shell commands: those that this machine must run, and those that the service ran.

use std::sync::Arc;

use agent_framework_core::types::{
    Content, FunctionCall, Letters, ShellCall, ShellOutput, ShellResult, spaced_json,
};
use serde_json::{Value, json};

use super::json::{Fields, Props, raw};

/// The mark of a result that nobody had to make. The program sends it with the next request.
const LOCAL_RESULT: &str = "agent_framework.local_tool_result";

/// Reads a `shell_call`, a `local_shell_call` or a `shell_call_output`. `tool` is the name of the tool that runs commands here.
pub(super) fn shell(item: &Arc<Value>, tool: Option<&str>) -> Vec<Content> {
    match item.kind() {
        "shell_call" => shell_call(item, tool),
        "local_shell_call" => vec![local_shell_call(item, tool)],
        _ => vec![shell_output(item)],
    }
}

fn shell_call(item: &Arc<Value>, tool: Option<&str>) -> Vec<Content> {
    let call_id = item.text("call_id").unwrap_or_default();
    let action = item.field("action").unwrap_or(&Value::Null);
    let max_output_length = action.number("max_output_length");
    let commands = texts(action.field("commands"));
    let is_local = match item.field("environment") {
        Some(environment) => environment.kind() == "local",
        // Some services leave the environment out. Then a tool that can run the command here gets it.
        None => true,
    };
    let local = tool.filter(|_| is_local && !call_id.is_empty() && item.filled("id").is_some());
    if let (Some(tool), Some([_, ..])) = (local, commands.as_deref()) {
        let commands = commands.unwrap_or_default();
        let command = commands.join("\n");
        let props = local_props("shell_call_output", None, commands);
        return vec![local_call(item, call_id, tool, command.trim(), props)];
    }
    let mut call = Content::from(ShellCall {
        call_id: Some(call_id.to_owned()),
        commands: Some(commands.unwrap_or_default()),
        timeout_ms: action.number("timeout_ms"),
        max_output_length,
        status: item.status(),
    });
    call.raw = raw(item);
    let is_empty = action
        .field("commands")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty);
    if local.is_none() || !is_empty {
        return vec![call];
    }
    // The service wants a result for each call, also for one without a command.
    let result = Content::from(ShellResult {
        call_id: Some(call_id.to_owned()),
        outputs: Some(Vec::new()),
        max_output_length,
    });
    vec![call, result.with_property(LOCAL_RESULT, true)]
}

fn local_shell_call(item: &Arc<Value>, tool: Option<&str>) -> Content {
    let call_id = item.text("call_id").unwrap_or_default();
    let action = item.field("action").unwrap_or(&Value::Null);
    let parts = texts(action.field("command")).unwrap_or_default();
    let command = parts
        .iter()
        .map(|part| quoted(part))
        .collect::<Vec<_>>()
        .join(" ");
    if let (Some(tool), Some(item_id)) = (tool, item.filled("id"))
        && !call_id.is_empty()
        && !parts.is_empty()
    {
        let props = local_props("local_shell_call_output", Some(item_id), parts);
        return local_call(item, call_id, tool, &command, props);
    }
    let mut call = Content::from(ShellCall {
        call_id: Some(call_id.to_owned()),
        commands: Some(
            Some(command)
                .filter(|text| !text.is_empty())
                .into_iter()
                .collect(),
        ),
        timeout_ms: action.number("timeout_ms"),
        max_output_length: None,
        status: item.status(),
    });
    call.raw = raw(item);
    call
}

fn local_call(
    item: &Arc<Value>,
    call_id: &str,
    tool: &str,
    command: &str,
    props: Props,
) -> Content {
    let arguments = spaced_json(&json!({"command": command}), Letters::Ascii, false);
    let mut call = Content::from(FunctionCall::new(call_id, tool, arguments));
    call.additional_properties = props.build();
    call.raw = raw(item);
    call
}

/// What the request needs to send the result back in the form of the call.
fn local_props(output_type: &str, item_id: Option<&str>, parts: Vec<String>) -> Props {
    let parts = Value::from(parts);
    Props::default()
        .ours("shell_output_type", output_type)
        .ours("local_shell_call_item_id", item_id)
        .ours("local_shell_command_parts", parts.clone())
        .flat("openai.responses.shell.output_type", output_type)
        .flat("openai.responses.local_shell.call_item_id", item_id)
        .flat("openai.local_shell_command_parts", parts)
}

fn shell_output(item: &Arc<Value>) -> Content {
    let outputs = item.list("output").iter().map(|output| {
        let outcome = output.field("outcome").unwrap_or(&Value::Null);
        let (exit_code, timed_out) = match outcome.kind() {
            "exit" => (outcome.number("exit_code"), Some(false)),
            "timeout" => (None, Some(true)),
            _ => (None, None),
        };
        let text = |key| output.text(key).map(str::to_owned);
        Content::from(ShellOutput {
            stdout: text("stdout"),
            stderr: text("stderr"),
            exit_code,
            timed_out,
        })
    });
    let mut result = Content::from(ShellResult {
        call_id: Some(item.text("call_id").unwrap_or_default().to_owned()),
        outputs: Some(outputs.collect()),
        max_output_length: item.number("max_output_length"),
    });
    result.raw = raw(item);
    result
}

/// A list of texts. A list with something else in it is no list of commands.
fn texts(list: Option<&Value>) -> Option<Vec<String>> {
    let texts = list?
        .as_array()?
        .iter()
        .map(|part| Some(part.as_str()?.to_owned()));
    texts.collect()
}

/// Writes one word of a command so that a POSIX shell reads it as it is.
fn quoted(word: &str) -> String {
    let is_safe = |byte: u8| byte.is_ascii_alphanumeric() || b"_@%+=:,./-".contains(&byte);
    if !word.is_empty() && word.bytes().all(is_safe) {
        return word.to_owned();
    }
    format!("'{}'", word.replace('\'', r#"'"'"'"#))
}
