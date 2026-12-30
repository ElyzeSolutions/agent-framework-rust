//! Shell commands: some run on this machine, others ran at the service.

use agent_framework_core::types::{Arguments, Content, ContentKind};
use agent_framework_openai::response::AnswerContext;
use serde_json::{Value, json};

use crate::answers::{
    added, answer, context, done, only, only_message, read, set, stream_with, to_json, types,
    with_local_shell,
};

fn whole(item: &Value, context: &AnswerContext) -> Vec<Content> {
    only_message(read(&answer(json!([item])), context).unwrap())
}

fn streamed(event: Value, context: AnswerContext) -> Vec<Content> {
    stream_with(&[event], context).updates.remove(0).contents
}

/// A finished call with these commands.
fn shell_call(environment: Value, commands: Value) -> Value {
    json!({
        "type": "shell_call",
        "id": "sh_1",
        "call_id": "shell-call-1",
        "action": {"commands": commands, "timeout_ms": 60000, "max_output_length": 4096},
        "environment": environment,
        "status": "completed",
    })
}

fn local_shell_call() -> Value {
    json!({
        "type": "local_shell_call",
        "id": "local-shell-item-1",
        "call_id": "local-shell-call-1",
        "action": {"command": ["python", "--version"], "timeout_ms": 30000},
        "status": "completed",
    })
}

/// Checks a call that the tool of this machine must run.
fn check_local(content: &Content, call_id: &str, command: &str) {
    let call = content.as_function_call().unwrap();
    assert_eq!(call.call_id, call_id);
    assert_eq!(call.name, "local_shell");
    let Some(Arguments::Text(arguments)) = &call.arguments else {
        panic!("{call:?}")
    };
    let arguments: Value = serde_json::from_str(arguments).unwrap();
    assert_eq!(arguments, json!({"command": command}));
    assert!(!call.informational_only);
}

fn check_hosted(content: &Content) {
    let expected = json!({
        "type": "shell_tool_call",
        "call_id": "shell-call-1",
        "commands": ["ls -la", "pwd"],
        "timeout_ms": 60000,
        "max_output_length": 4096,
        "status": "completed",
        "additional_properties": {},
    });
    assert_eq!(to_json(content), expected);
}

#[test]
fn test_response_content_creation_with_local_shell_call_maps_to_function_call() {
    let contents = whole(&local_shell_call(), &with_local_shell());
    let content = only(&contents);
    check_local(content, "local-shell-call-1", "python --version");
    assert_eq!(
        content.additional_properties["openai.responses.local_shell.call_item_id"],
        "local-shell-item-1"
    );
}

fn check_not_executable(item: &Value) {
    let answer = read(&answer(json!([item])), &with_local_shell()).unwrap();
    let contents = only_message(answer);
    let is_call = contents.iter().any(|it| it.as_function_call().is_some());
    assert!(!is_call, "{item}");
    let events = [added(item), done(item)];
    for update in stream_with(&events, with_local_shell()).updates {
        let is_call = |content: &Content| content.as_function_call().is_some();
        assert!(!update.contents.iter().any(is_call), "{item}");
    }
}

#[test]
fn test_malformed_local_shell_call_is_not_executable() {
    for (kind, id, command) in [
        ("local_shell_call", json!(null), json!(["echo", "ok"])),
        ("local_shell_call", json!("item-1"), json!("echo ok")),
        (
            "forged_local_shell_call",
            json!("item-1"),
            json!(["echo", "ok"]),
        ),
    ] {
        let mut item = local_shell_call();
        set(
            &mut item,
            json!({"type": kind, "id": id, "action": {"command": command}}),
        );
        check_not_executable(&item);
    }
}

#[test]
fn test_malformed_local_environment_shell_call_is_not_executable() {
    for (id, call_id, commands) in [
        (json!(null), json!("call-1"), json!(["echo ok"])),
        (json!("item-1"), json!(null), json!(["echo ok"])),
        (json!("item-1"), json!("call-1"), json!("echo ok")),
        (json!("item-1"), json!("call-1"), json!([])),
    ] {
        let mut item = shell_call(json!({"type": "local"}), commands);
        set(&mut item, json!({"id": id, "call_id": call_id}));
        check_not_executable(&item);
    }
}

/// The parser runs nothing. It gives a call that nobody runs, and its result.
#[test]
fn test_empty_local_shell_call_parsing_emits_pair_without_execution() {
    let item = shell_call(json!({"type": "local"}), json!([]));
    let read = stream_with(&[done(&item)], with_local_shell());
    for contents in [
        read.updates[0].contents.clone(),
        read.contents(),
        whole(&item, &with_local_shell()),
    ] {
        assert_eq!(types(&contents), ["shell_tool_call", "shell_tool_result"]);
        assert_eq!(to_json(&contents[0])["call_id"], "shell-call-1");
        assert_eq!(to_json(&contents[1])["call_id"], "shell-call-1");
        assert_eq!(to_json(&contents[1])["outputs"], json!([]));
    }
}

#[test]
fn test_empty_shell_result_is_not_synthesized_for_hosted_unconfigured_or_malformed_calls() {
    let hosted = json!({"type": "container_reference"});
    let local = json!({"type": "local"});
    let (id, call_id) = (json!("sh_empty"), json!("call_empty"));
    let null = json!(null);
    for (environment, has_tool, id, call_id, commands) in [
        (&hosted, true, &id, &call_id, json!([])),
        (&local, false, &id, &call_id, json!([])),
        (&null, false, &id, &call_id, json!([])),
        (&local, true, &null, &call_id, json!([])),
        (&local, true, &id, &null, json!([])),
        (&local, true, &id, &call_id, json!(null)),
        (&local, true, &id, &call_id, json!([1])),
    ] {
        let mut item = shell_call(environment.clone(), commands);
        set(&mut item, json!({"id": id, "call_id": call_id}));
        let context = if has_tool {
            with_local_shell()
        } else {
            context()
        };
        assert_eq!(
            types(&whole(&item, &context)),
            ["shell_tool_call"],
            "{item}"
        );
    }
}

#[test]
fn test_response_content_creation_with_shell_call_remains_hosted_with_local_tool() {
    let environment = json!({"type": "container_reference"});
    let item = shell_call(environment, json!(["ls -la", "pwd"]));
    check_hosted(only(&whole(&item, &with_local_shell())));
}

#[test]
fn test_foundry_shell_call_without_environment_uses_registered_local_executor() {
    let item = shell_call(json!(null), json!(["ls -la", "pwd"]));
    let contents = whole(&item, &with_local_shell());
    check_local(only(&contents), "shell-call-1", "ls -la\npwd");
}

#[test]
fn test_foundry_shell_call_without_environment_without_local_executor_remains_hosted() {
    let item = shell_call(json!(null), json!(["ls -la", "pwd"]));
    check_hosted(only(&whole(&item, &context())));
}

fn shell_output() -> Value {
    json!({
        "type": "shell_call_output",
        "id": "sho_1",
        "call_id": "shell-call-1",
        "output": [{
            "stdout": "hello world\n",
            "stderr": "",
            "outcome": {"type": "exit", "exit_code": 0},
        }],
        "max_output_length": 4096,
    })
}

fn check_output(content: &Content) {
    let expected = json!({
        "type": "shell_tool_result",
        "call_id": "shell-call-1",
        "outputs": [{
            "type": "shell_command_output",
            "stdout": "hello world\n",
            "stderr": "",
            "exit_code": 0,
            "timed_out": false,
            "additional_properties": {},
        }],
        "max_output_length": 4096,
        "additional_properties": {},
    });
    assert_eq!(to_json(content), expected);
}

#[test]
fn test_response_content_creation_with_shell_call_output() {
    check_output(only(&whole(&shell_output(), &context())));
}

#[test]
fn test_response_content_creation_with_shell_call_timeout() {
    let contents = whole(
        &json!({
            "type": "shell_call_output",
            "call_id": "shell-call-t",
            "output": [{
                "stdout": "partial output",
                "stderr": null,
                "outcome": {"type": "timeout"},
            }],
            "max_output_length": null,
        }),
        &context(),
    );
    let ContentKind::ShellResult(result) = &only(&contents).kind else {
        panic!("{contents:?}")
    };
    let output = only(result.outputs.as_deref().unwrap());
    let ContentKind::ShellOutput(output) = &output.kind else {
        panic!("{output:?}")
    };
    assert_eq!(output.stdout.as_deref(), Some("partial output"));
    assert_eq!(output.timed_out, Some(true));
    assert_eq!(output.exit_code, None);
}

#[test]
fn test_parse_chunk_from_openai_shell_call_added_defers_command() {
    let mut item = shell_call(json!(null), json!([]));
    set(&mut item, json!({"status": "in_progress"}));
    assert_eq!(streamed(added(&item), with_local_shell()), []);
}

#[test]
fn test_parse_chunk_from_openai_shell_call_done_remains_hosted() {
    let environment = json!({"type": "container_reference"});
    let item = shell_call(environment, json!(["ls -la", "pwd"]));
    check_hosted(only(&streamed(done(&item), with_local_shell())));
}

fn check_local_done(environment: Value) {
    let item = shell_call(environment, json!(["python --version"]));
    let contents = streamed(done(&item), with_local_shell());
    let content = only(&contents);
    check_local(content, "shell-call-1", "python --version");
    assert_eq!(
        content.additional_properties["openai.responses.shell.output_type"],
        "shell_call_output"
    );
}

#[test]
fn test_parse_chunk_from_openai_local_environment_shell_call_done_emits_command() {
    check_local_done(json!({"type": "local"}));
}

#[test]
fn test_parse_chunk_from_openai_shell_call_without_environment_emits_command() {
    check_local_done(json!(null));
}

#[test]
fn test_parse_chunk_from_openai_shell_call_output_added_defers_result() {
    let item = json!({
        "type": "shell_call_output",
        "call_id": "shell-call-1",
        "output": [],
        "max_output_length": null,
    });
    assert_eq!(streamed(added(&item), context()), []);
}

#[test]
fn test_parse_chunk_from_openai_shell_call_output_done_emits_result() {
    check_output(only(&streamed(done(&shell_output()), context())));
}
