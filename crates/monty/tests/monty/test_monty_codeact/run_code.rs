//! What happens with the questions of the interpreter.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::JsonMap;
use agent_framework_core::{Tool, ToolContext, ToolError};
use agent_framework_monty::parts::{Outcome, contents};
use agent_framework_monty::{Answer, HostFailure, MontyError, MontyOptions, Step};
use agent_framework_testkit::{in_time, tool};
use serde_json::{Value, json};

use crate::common::{Play, Script, errors, execute, provider, texts, with_tools};
use crate::helpers::{add_tool, turn_of};

pub fn call(id: u32, name: &str, args: &[&str], kwargs: Value) -> Step {
    let Value::Object(kwargs) = kwargs else {
        panic!("the arguments need names");
    };
    Step::Call {
        id,
        name: name.to_owned(),
        args: args.iter().map(|arg| Value::from(*arg)).collect(),
        kwargs,
    }
}

fn failure(kind: &str, message: &str) -> Answer {
    Answer::Raise(HostFailure::new(kind, message))
}

/// Runs these steps with these tools.
async fn play(tools: Vec<Tool>, steps: Vec<Step>) -> Vec<Answer> {
    let script = Script::steps(steps);
    let provider = provider(Arc::new(script.clone()), with_tools(tools));
    in_time(execute(&provider.tool(), "code")).await;
    script.answers()
}

#[tokio::test]
async fn test_run_code_with_no_tools_returns_default_text() {
    let script = Script::default();
    let provider = provider(Arc::new(script.clone()), MontyOptions::default());
    let contents = execute(&provider.tool(), "None").await;
    assert_eq!(
        texts(&contents),
        ["Code executed successfully without output."]
    );
    let program = script.last_program();
    assert_eq!(program.code, "import asyncio\n\nNone");
    assert_eq!(program.script_name, "codeact.py");
    assert_eq!(program.type_stubs, None);
}

#[tokio::test]
async fn test_run_code_surfaces_stdout_and_output() {
    let script = Script::new([Play::Print("hello\n"), Play::Step(Step::Done(json!(42)))]);
    let provider = provider(Arc::new(script), MontyOptions::default());
    let contents = execute(&provider.tool(), "print('hello')").await;
    assert_eq!(texts(&contents), ["hello\n", "42"]);
}

#[tokio::test]
async fn test_run_code_direct_typed_call_invokes_registered_tool() {
    let steps = vec![
        call(1, "add_tool", &[], json!({"a": 2, "b": 3})),
        Step::Wait(vec![1]),
    ];
    let answers = play(vec![add_tool()], steps).await;
    let results = Answer::Results(vec![(1, Ok(json!(5)))]);
    assert_eq!(answers, [Answer::Later, results]);
}

#[tokio::test]
async fn test_run_code_direct_typed_call_with_positional_arguments_is_rejected_without_invoking_host()
 {
    let record = tool("record", &[], |_| "recorded".to_owned());
    let steps = vec![call(5, "record", &["positional"], json!({}))];
    let answers = play(vec![record.clone()], steps).await;
    let text = "record accepts keyword arguments only. Use keyword arguments for parameters.";
    assert_eq!(answers, [failure("TypeError", text)]);
    assert_eq!(record.call_count(), 0);
}

#[tokio::test]
async fn test_run_code_call_tool_fallback_invokes_registered_tool() {
    let steps = vec![
        call(7, "call_tool", &["add_tool"], json!({"a": 4, "b": 8})),
        Step::Wait(vec![7]),
    ];
    let answers = play(vec![add_tool()], steps).await;
    assert_eq!(answers[1], Answer::Results(vec![(7, Ok(json!(12)))]));
}

#[tokio::test]
async fn test_run_code_unknown_tool_returns_nameerror_resume() {
    let steps = vec![call(11, "does_not_exist", &[], json!({}))];
    let answers = play(vec![add_tool()], steps).await;
    let text = "Function 'does_not_exist' is not available.";
    assert_eq!(answers, [failure("NameError", text)]);
}

#[tokio::test]
async fn test_run_code_os_function_is_rejected_with_permissionerror() {
    let name = "os.listdir".to_owned();
    let answers = play(vec![add_tool()], vec![Step::System { name }]).await;
    let text = "OS and filesystem calls are not available.";
    assert_eq!(answers, [failure("PermissionError", text)]);
}

#[tokio::test]
async fn test_when_any_returns_nameerror_now_that_it_is_removed() {
    let steps = vec![call(99, "when_any", &["add_tool"], json!({}))];
    let answers = play(vec![add_tool()], steps).await;
    let text = "Function 'when_any' is not available.";
    assert_eq!(answers, [failure("NameError", text)]);
}

#[tokio::test]
async fn test_run_code_call_tool_with_unregistered_name_returns_error() {
    let steps = vec![call(20, "call_tool", &["missing"], json!({}))];
    let answers = play(vec![add_tool()], steps).await;
    let text = "Tool 'missing' is not registered. Available tools: add_tool";
    assert_eq!(answers, [failure("ValueError", text)]);
}

#[tokio::test]
async fn test_run_code_returns_error_content_on_runtime_failure() {
    for detailed_errors in [false, true] {
        let script = Script::new([Play::Fail(MontyError::Runtime("boom".to_owned()))]);
        let options = MontyOptions {
            detailed_errors,
            ..MontyOptions::default()
        };
        let contents = execute(&provider(Arc::new(script), options).tool(), "x = 1").await;
        assert_eq!(contents.len(), 1);
        let errors = errors(&contents);
        assert_eq!(errors[0].message.as_deref(), Some("Execution error"));
        let details = errors[0].error_details.as_deref();
        assert_eq!(details, detailed_errors.then_some("boom"));
    }
}

#[tokio::test]
async fn test_detailed_error_policy_is_snapshotted_and_not_a_code_parameter() {
    for detailed_errors in [false, true] {
        let options = MontyOptions {
            detailed_errors,
            ..MontyOptions::default()
        };
        let provider = provider(Arc::new(Script::default()), options);
        assert_eq!(provider.state()["include_detailed_errors"], detailed_errors);
        let turn = turn_of(&provider).await;
        let state: Value = turn.session.get("monty_codeact").unwrap().unwrap();
        assert_eq!(state["include_detailed_errors"], detailed_errors);
        let schema = &turn.tools[0].spec().parameters;
        let names: Vec<_> = schema["properties"].as_object().unwrap().keys().collect();
        assert_eq!(names, ["code"]);
    }
}

#[test]
fn test_build_execution_contents_handles_truncation_and_non_json_output() {
    let outcome = |printed: &str, value: Value| Outcome {
        value,
        printed: printed.to_owned(),
        is_cut: true,
    };
    // Here each value is JSON.
    let cut = contents(&outcome("hello", json!({"a": [1, "é"]})), 100);
    let expected = ["hello\n\n[stdout truncated]", r#"{"a": [1, "é"]}"#];
    assert_eq!(texts(&cut), expected);
    let only = contents(&outcome("", Value::Null), 100);
    assert_eq!(texts(&only), ["[stdout truncated]"]);
}

#[tokio::test]
async fn test_invoke_tool_awaits_partial_wrapped_async_method() {
    let adder = Tool::with_schema(
        "adder",
        "Add.",
        json!({"type": "object", "properties": {}}),
        |_: JsonMap, _| async {
            tokio::task::yield_now().await;
            agent_framework_core::Json(13)
        },
    );
    let steps = vec![call(7, "adder", &[], json!({})), Step::Wait(vec![7])];
    let answers = play(vec![adder], steps).await;
    assert_eq!(answers[1], Answer::Results(vec![(7, Ok(json!(13)))]));
}

/// The calls of a tool that can run once.
fn limited() -> Tool {
    let run = |_: JsonMap, _| async {
        tokio::task::yield_now().await;
        agent_framework_core::Json(42)
    };
    let schema = json!({"type": "object", "properties": {}});
    let tool = Tool::with_schema("limited", "", schema, run);
    tool.max_calls(std::num::NonZeroU32::MIN)
}

/// The answer for the code when a tool failed.
fn hidden() -> HostFailure {
    HostFailure::new("RuntimeError", "Host tool execution failed.")
}

fn one_call() -> Vec<Step> {
    vec![call(1, "limited", &[], json!({})), Step::Wait(vec![1])]
}

#[tokio::test]
async fn test_concurrent_tool_callbacks_share_registered_invocation_limit() {
    let tool = limited();
    let runs = (0..8).map(|_| play(vec![tool.clone()], one_call()));
    let answers = futures_util::future::join_all(runs).await;
    let count = |wanted: &Answer| {
        answers
            .iter()
            .filter(|answers| answers[1] == *wanted)
            .count()
    };
    assert_eq!(count(&Answer::Results(vec![(1, Ok(json!(42)))])), 1);
    assert_eq!(count(&Answer::Results(vec![(1, Err(hidden()))])), 7);
    assert_eq!(tool.call_count(), 1);
}

#[tokio::test]
async fn test_provider_runs_share_registered_tool_invocation_limit() {
    let tool = limited();
    let script = Script::default();
    let provider = provider(Arc::new(script.clone()), with_tools(vec![tool.clone()]));
    for expected in [Ok(json!(42)), Err(hidden())] {
        let turn = turn_of(&provider).await;
        script.play(one_call().into_iter().map(Play::Step));
        execute(&turn.tools[0], "await limited()").await;
        let last = script.answers().pop().unwrap();
        assert_eq!(last, Answer::Results(vec![(1, expected)]));
        assert_eq!(tool.call_count(), 1);
        // The next run is a program of its own.
        script.play([Play::Step(Step::Done(Value::Null))]);
        execute(&turn.tools[0], "None").await;
    }
}

/// The text of a refused direct call.
async fn refusal(tool: &Tool) -> String {
    let call = tool.invoke_raw(JsonMap::new(), ToolContext::default());
    match call.await.unwrap_err() {
        ToolError::Refused(text) => text,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn test_tool_callbacks_share_registered_invocation_limit() {
    let tool = limited();
    let copy = tool.clone();
    let result = copy.invoke_raw(JsonMap::new(), ToolContext::default());
    assert_eq!(result.await.unwrap(), 42);
    for tool in [&tool, &copy] {
        assert!(refusal(tool).await.contains("maximum invocation limit"));
    }
    assert_eq!(tool.call_count(), 1);
    tool.reset_counts();
    let answers = play(vec![copy.clone()], one_call()).await;
    assert_eq!(answers[1], Answer::Results(vec![(1, Ok(json!(42)))]));
    assert_eq!(tool.call_count(), 1);
}

#[tokio::test]
async fn test_tool_callbacks_share_registered_exception_limit() {
    let failing = agent_framework_testkit::failing_tool("limited", "expected failure");
    let failing = failing.max_failures(std::num::NonZeroU32::MIN);
    let answers = play(vec![failing.clone()], one_call()).await;
    assert_eq!(answers[1], Answer::Results(vec![(1, Err(hidden()))]));
    assert!(refusal(&failing).await.contains("maximum exception limit"));
    assert_eq!((failing.call_count(), failing.failure_count()), (1, 1));
}

#[tokio::test]
async fn test_tool_callback_preserves_bound_instance_and_result_parser() {
    let parsed = Arc::new(Mutex::new(Vec::new()));
    let make = || {
        let count = Arc::new(Mutex::new(0));
        let schema = json!({"type": "object", "properties": {}});
        let tool = Tool::with_schema("limited", "", schema, move |_: JsonMap, _| {
            let mut count = count.lock().unwrap();
            *count += 1;
            std::future::ready(agent_framework_core::Json(*count))
        });
        let seen = Arc::clone(&parsed);
        let tool = tool.with_result_parser(move |value: Value| {
            seen.lock().unwrap().push(value);
            "parsed"
        });
        tool.max_calls(std::num::NonZeroU32::MIN)
    };
    let (first, second) = (make(), make());
    let one = Answer::Results(vec![(1, Ok(json!(1)))]);
    for tool in [&first, &second] {
        assert_eq!(play(vec![tool.clone()], one_call()).await[1], one);
        assert_eq!(tool.call_count(), 1);
    }
    assert!(refusal(&first).await.contains("maximum invocation limit"));
    // The code gets the plain value. The parser is for the model.
    assert!(parsed.lock().unwrap().is_empty());
    first.reset_counts();
    let contents = first.invoke(JsonMap::new(), ToolContext::default()).await;
    assert_eq!(texts(&contents.unwrap()), ["parsed"]);
    assert_eq!(*parsed.lock().unwrap(), [json!(2)]);
}
