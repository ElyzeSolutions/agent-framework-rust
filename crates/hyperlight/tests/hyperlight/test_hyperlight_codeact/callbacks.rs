//! Calls of tools out of the code.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Error, JsonMap};
use agent_framework_core::{Json, Tool, ToolContext, ToolError};
use agent_framework_hyperlight::{HostFailure, HyperlightOptions};
use agent_framework_testkit::{failing_tool, tool};
use serde_json::{Value, json};

use crate::common::{Fake, execute, provider, said, try_execute, with_tools};

/// What the code gets from this tool.
async fn call(tool: Tool, arguments: Value, detailed_errors: bool) -> Result<Value, HostFailure> {
    let answer = Arc::new(Mutex::new(None));
    let (name, seen) = (tool.name().to_owned(), Arc::clone(&answer));
    let fake = Fake::new(move |stage, _| {
        *seen.lock().unwrap() = Some(stage.call(&name, arguments.clone()));
        Ok(said(""))
    });
    let options = HyperlightOptions {
        detailed_errors,
        ..with_tools(vec![tool])
    };
    execute(&provider(&fake.sandboxes(), options).tool(), "code").await;
    let answer = answer.lock().unwrap().take();
    answer.unwrap()
}

fn weather() -> Tool {
    let schema = json!({"type": "object", "properties": {"city": {"type": "string"}}});
    Tool::with_schema("get_weather", "", schema, |values: JsonMap, _| async move {
        Json(json!({"city": values["city"], "temp_c": 21.5}))
    })
}

#[tokio::test]
async fn test_make_sandbox_callback_returns_native_dict() {
    let answer = call(weather(), json!({"city": "Seattle"}), false).await;
    assert_eq!(answer.unwrap(), json!({"city": "Seattle", "temp_c": 21.5}));
}

#[tokio::test]
async fn test_make_sandbox_callback_bypasses_user_result_parser() {
    let tool = weather().with_result_parser(|_: Value| -> &str { panic!("only for the model") });
    let answer = call(tool, json!({"city": "Bern"}), false).await;
    assert_eq!(answer.unwrap()["city"], "Bern");
}

#[tokio::test]
async fn test_make_sandbox_callback_propagates_exceptions() {
    let answer = call(failing_tool("boom", "nope"), Value::Null, true).await;
    assert!(answer.unwrap_err().message.contains("nope"));
}

#[tokio::test]
async fn test_sandbox_callback_redacts_errors_unless_explicitly_enabled() {
    let detail = "synthetic backend diagnostic";
    let late = Tool::with_schema(
        "failing_host_tool",
        "",
        json!({"type": "object", "properties": {}}),
        move |_: JsonMap, _| async move {
            tokio::task::yield_now().await;
            Err::<String, _>(ToolError::message(detail))
        },
    );
    for tool in [failing_tool("failing_host_tool", detail), late] {
        let error = call(tool.clone(), Value::Null, true).await.unwrap_err();
        assert!(error.message.contains(detail));
        let error = call(tool, Value::Null, false).await.unwrap_err();
        let hidden = HostFailure::new("RuntimeError", "Host tool execution failed.");
        assert_eq!(error, hidden);
    }
}

#[tokio::test]
async fn test_error_policy_preserves_callback_cancellation() {
    // In Rust a tool ends the whole run with `Abort`. The code cannot catch it.
    for detailed_errors in [false, true] {
        let schema = json!({"type": "object", "properties": {}});
        let abort = Tool::with_schema("cancelled_host_tool", "", schema, |_: JsonMap, _| {
            std::future::ready(Err::<String, _>(ToolError::Abort(Error::other("stop"))))
        });
        let fake = Fake::new(|stage, code| {
            if code == "abort" {
                assert!(stage.call("cancelled_host_tool", Value::Null).is_err());
                return Err(stage.wait_for_kill());
            }
            Ok(said("ok\n"))
        });
        let options = HyperlightOptions {
            detailed_errors,
            ..with_tools(vec![abort])
        };
        let run_tool = provider(&fake.sandboxes(), options).tool();
        let result = try_execute(&run_tool, "abort", ToolContext::default()).await;
        assert!(matches!(result, Err(ToolError::Abort(_))));
        // The sandbox is ready for the next run.
        execute(&run_tool, "next").await;
        assert_eq!(fake.setups().len(), 1);
    }
}

#[tokio::test]
async fn test_error_policy_is_snapshotted_and_part_of_the_sandbox_cache_key() {
    // Here the tools run outside of the sandbox, so one sandbox serves both policies and never mixes them.
    let fake = Fake::new(|stage, _| {
        let error = stage.call("boom", Value::Null).unwrap_err();
        Ok(said(error.message))
    });
    let sandboxes = fake.sandboxes();
    let tool = |detailed_errors| {
        let options = HyperlightOptions {
            detailed_errors,
            ..with_tools(vec![failing_tool("boom", "secret")])
        };
        let provider = provider(&sandboxes, options);
        assert_eq!(provider.state()["include_detailed_errors"], detailed_errors);
        provider.tool()
    };
    for (detailed_errors, is_shown) in [(false, false), (true, true), (false, false)] {
        let tool = tool(detailed_errors);
        let names = tool.spec().parameters["properties"].as_object().unwrap();
        assert_eq!(names.keys().collect::<Vec<_>>(), ["code"]);
        let contents = execute(&tool, "code").await;
        let text = contents[0].as_text().unwrap();
        assert_eq!(text.contains("secret"), is_shown, "{text}");
    }
    assert_eq!(fake.setups().len(), 1);
}

#[tokio::test]
async fn test_sandbox_cache_replacement_preserves_run_snapshots_and_identity_semantics() {
    let fake = Fake::new(|stage, _| {
        let text = stage.call("compute", Value::Null).unwrap();
        Ok(said(text.as_str().unwrap()))
    });
    let named = |text: &'static str| tool("compute", &[], move |_| text.to_owned());
    let provider = provider(&fake.sandboxes(), with_tools(vec![named("original")]));
    let previous = provider.tool();
    execute(&previous, "code").await;
    provider.remove_tool("compute");
    provider.add_tools([named("replacement")]);
    let current = provider.tool();
    for (tool, text) in [
        (&current, "replacement"),
        (&current, "replacement"),
        (&previous, "original"),
    ] {
        assert_eq!(execute(tool, "code").await[0].as_text(), Some(text));
    }
    // Each run calls its own tools, so one sandbox is enough.
    assert_eq!(fake.setups().len(), 1);
}

#[tokio::test]
async fn test_sandbox_cache_retains_tool_identity_until_entry_removed() {
    // The sandbox knows only the name of the tool, so it does not keep the tool.
    let fake = Fake::new(|_, _| Ok(said("ok\n")));
    let used = Arc::new(());
    let original = {
        let used = Arc::clone(&used);
        tool("compute", &[], move |_| format!("{used:?}"))
    };
    let provider = provider(&fake.sandboxes(), with_tools(vec![original]));
    execute(&provider.tool(), "code").await;
    assert_eq!(Arc::strong_count(&used), 2);
    provider.clear_tools();
    assert_eq!(Arc::strong_count(&used), 1);
}
