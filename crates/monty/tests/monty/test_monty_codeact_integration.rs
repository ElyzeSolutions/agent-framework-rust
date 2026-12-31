//! Whole runs of the tool. The programs are Rust functions that do what the Python code of the original test does.

mod agent;
mod files;
#[cfg(feature = "pool")]
mod real;

use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_framework_core::types::{Content, Error, JsonMap};
use agent_framework_core::{Json, Tool, ToolContext, ToolError};
use agent_framework_monty::{MontyOptions, MontyRuntime};
use agent_framework_testkit::{failing_tool, in_time};
use serde_json::{Value, json};

use crate::common::{
    errors, execute, guest, no_arguments, provider, texts, try_execute, with_tools,
};
use crate::helpers::numbers;

pub fn add() -> Tool {
    let texts = ["First addend", "Second addend"];
    numbers("add", "Return a + b.", texts, |a, b| a + b)
}

/// Runs a program with these tools and gives the texts.
async fn run(runtime: Arc<dyn MontyRuntime>, tools: Vec<Tool>) -> Vec<String> {
    let tool = provider(runtime, with_tools(tools)).tool();
    let contents = in_time(execute(&tool, "code")).await;
    assert_eq!(errors(&contents).len(), 0);
    texts(&contents).into_iter().map(str::to_owned).collect()
}

#[tokio::test]
async fn test_plain_python_print_round_trips() {
    let runtime = guest(|guest| async move {
        guest.print("hello world");
        Ok(Value::Null)
    });
    assert_eq!(run(runtime, vec![]).await, ["hello world\n"]);
}

#[tokio::test]
async fn test_last_expression_value_is_returned() {
    let runtime = guest(|_| async { Ok(json!(5 + 7)) });
    assert_eq!(run(runtime, vec![]).await, ["12"]);
}

#[tokio::test]
async fn test_direct_typed_tool_call_invokes_host() {
    // `print(await add(a=2, b=3))`
    let runtime = guest(|mut guest| async move {
        let sum = guest.call("add", json!({"a": 2, "b": 3})).await?;
        guest.print(sum);
        Ok(Value::Null)
    });
    assert_eq!(run(runtime, vec![add()]).await, ["5\n"]);
}

#[tokio::test]
async fn test_call_tool_fallback_invokes_host() {
    let runtime = guest(|mut guest| async move {
        let sum = guest.call_tool("add", json!({"a": 4, "b": 8})).await?;
        guest.print(sum);
        Ok(Value::Null)
    });
    assert_eq!(run(runtime, vec![add()]).await, ["12\n"]);
}

#[tokio::test]
async fn test_async_host_tool_is_awaited() {
    let schema = json!({"type": "object", "properties": {"value": {"type": "string"}}});
    let echo = Tool::with_schema("async_echo", "", schema, |values: JsonMap, _| async move {
        tokio::task::yield_now().await;
        values["value"].as_str().unwrap().to_owned()
    });
    let runtime =
        guest(|mut guest| async move { guest.call("async_echo", json!({"value": "ping"})).await });
    assert_eq!(run(runtime, vec![echo]).await, ["\"ping\""]);
}

const SECRET: &str = "synthetic backend diagnostic";

/// Calls the failing tool. `handling` says what the code does with the exception.
fn failing_program(uses_call_tool: bool, handling: &'static str) -> Arc<dyn MontyRuntime> {
    guest(move |mut guest| async move {
        let name = "failing_host_tool";
        let result = if uses_call_tool {
            guest.call_tool(name, json!({})).await
        } else {
            guest.call(name, json!({})).await
        };
        let failure = result.unwrap_err();
        match handling {
            "print" => {
                guest.print(failure.message);
                Ok(Value::Null)
            }
            "value" => Ok(failure.message.into()),
            _ => Err(failure),
        }
    })
}

#[tokio::test]
async fn test_host_error_details_require_trusted_opt_in() {
    for uses_call_tool in [false, true] {
        for handling in ["print", "value", "uncaught"] {
            for detailed_errors in [false, true] {
                let options = MontyOptions {
                    detailed_errors,
                    ..with_tools(vec![failing_tool("failing_host_tool", SECRET)])
                };
                let runtime = failing_program(uses_call_tool, handling);
                let contents = execute(&provider(runtime, options).tool(), "code").await;
                let json: Vec<_> = contents.iter().map(Content::to_json).collect();
                let json = serde_json::to_string(&json).unwrap();
                assert_eq!(json.contains(SECRET), detailed_errors, "{json}");
                if handling == "uncaught" {
                    assert_eq!(errors(&contents).len(), 1);
                } else if !detailed_errors {
                    assert!(json.contains("Host tool execution failed."));
                }
            }
        }
    }
}

#[tokio::test]
async fn test_concurrent_executions_keep_error_policies_separate() {
    let failing = failing_tool("failing_host_tool", SECRET);
    let tool = |detailed_errors| {
        let options = MontyOptions {
            detailed_errors,
            ..with_tools(vec![failing.clone()])
        };
        provider(failing_program(false, "print"), options).tool()
    };
    let (hidden, detailed) = (tool(false), tool(true));
    let (hidden, detailed) = tokio::join!(execute(&hidden, "code"), execute(&detailed, "code"));
    assert!(!texts(&hidden)[0].contains(SECRET));
    assert!(texts(&detailed)[0].contains(SECRET));
    assert_eq!(failing.call_count(), 2);
}

#[tokio::test]
async fn test_error_policy_preserves_host_cancellation() {
    // In Rust a tool ends the whole run with `Abort`.
    for detailed_errors in [false, true] {
        let run = |_: JsonMap, _| {
            std::future::ready(Err::<String, _>(ToolError::Abort(Error::other("stop"))))
        };
        let cancelled = Tool::with_schema("failing_host_tool", "", no_arguments(), run);
        let options = MontyOptions {
            detailed_errors,
            ..with_tools(vec![cancelled])
        };
        let tool = provider(failing_program(false, "print"), options).tool();
        let result = try_execute(&tool, "code", ToolContext::default()).await;
        assert!(matches!(result, Err(ToolError::Abort(_))));
    }
}

fn limited() -> Tool {
    let run = |_: JsonMap, _| async {
        tokio::task::yield_now().await;
        Json(42)
    };
    let tool = Tool::with_schema("limited", "", no_arguments(), run);
    tool.max_calls(std::num::NonZeroU32::MIN)
}

#[tokio::test]
async fn test_host_tool_invocation_limit_across_code_executions() {
    for uses_call_tool in [false, true] {
        let limited = limited();
        // The code is the number of calls.
        let runtime = guest(move |mut guest| async move {
            let calls = guest.program.code.lines().last().unwrap().parse().unwrap();
            let mut last = Value::Null;
            for _ in 0..calls {
                last = if uses_call_tool {
                    guest.call_tool("limited", json!({})).await?
                } else {
                    guest.call("limited", json!({})).await?
                };
            }
            Ok(last)
        });
        let tool = provider(runtime, with_tools(vec![limited.clone()])).tool();
        assert_eq!(texts(&execute(&tool, "1").await), ["42"]);
        for _ in 0..2 {
            assert_eq!(errors(&execute(&tool, "1").await).len(), 1);
        }
        assert_eq!(limited.call_count(), 1);
        limited.reset_counts();
        assert_eq!(errors(&execute(&tool, "2").await).len(), 1);
        assert_eq!(limited.call_count(), 1);
    }
}

#[tokio::test]
async fn test_concurrent_code_calls_share_host_tool_invocation_limit() {
    let limited = limited();
    let runtime = guest(|mut guest| async move {
        let calls: usize = guest.program.code.lines().last().unwrap().parse().unwrap();
        let calls = vec![("limited", vec![], json!({})); calls];
        guest.gather(calls).await.into_iter().collect()
    });
    let tool = provider(runtime, with_tools(vec![limited.clone()])).tool();
    let runs = (0..4).map(|_| execute(&tool, "1"));
    let runs = futures_util::future::join_all(runs).await;
    let good = runs.iter().filter(|run| texts(run) == ["[42]"]).count();
    let bad = runs.iter().filter(|run| errors(run).len() == 1).count();
    assert_eq!((good, bad), (1, 3));
    assert_eq!(limited.call_count(), 1);
    limited.reset_counts();
    assert_eq!(errors(&execute(&tool, "4").await).len(), 1);
    assert_eq!(limited.call_count(), 1);
}

#[tokio::test]
async fn test_asyncio_gather_fans_out_tool_calls_concurrently() {
    let slow = |name: &str, value: i64| {
        Tool::with_schema(name, "", no_arguments(), move |_: JsonMap, _| async move {
            tokio::time::sleep(Duration::from_millis(250)).await;
            Json(value)
        })
    };
    let runtime = guest(|mut guest| async move {
        let calls = ["slow_a", "slow_b"].map(|name| (name, vec![], json!({})));
        guest.gather(calls.into()).await.into_iter().collect()
    });
    let start = Instant::now();
    let texts = run(runtime, vec![slow("slow_a", 1), slow("slow_b", 2)]).await;
    assert_eq!(texts, ["[1, 2]"]);
    assert!(start.elapsed() < Duration::from_millis(450));
}

#[tokio::test]
async fn test_os_calls_are_blocked() {
    // `os.listdir('/')`
    let runtime = guest(|mut guest| async move {
        let failure = guest.file("/").await.unwrap_err();
        guest.print(format!("blocked: {}", failure.kind));
        Ok(Value::Null)
    });
    assert_eq!(run(runtime, vec![]).await, ["blocked: PermissionError\n"]);
}

#[tokio::test]
async fn test_unknown_tool_call_returns_clean_error() {
    let runtime = guest(|mut guest| async move {
        let failure = guest.call_tool("missing", json!({})).await.unwrap_err();
        guest.print(format!("err: {} {}", failure.kind, failure.message));
        Ok(Value::Null)
    });
    let texts = run(runtime, vec![add()]).await;
    let text = "err: ValueError Tool 'missing' is not registered. Available tools: add\n";
    assert_eq!(texts, [text]);
}

#[tokio::test]
async fn test_print_truncation_caps_output() {
    let runtime = guest(|guest| async move {
        for _ in 0..2000 {
            guest.print("é".repeat(64));
        }
        Ok(Value::Null)
    });
    let texts = run(runtime, vec![]).await;
    assert_eq!(texts.len(), 1);
    let (printed, note) = texts[0].split_once("\n\n").unwrap();
    assert_eq!(printed.chars().count(), 8192);
    assert_eq!(note, "[stdout truncated]");
}
