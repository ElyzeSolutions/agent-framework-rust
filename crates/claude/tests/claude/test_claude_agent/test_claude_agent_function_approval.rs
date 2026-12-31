use std::sync::{Arc, Mutex};

use agent_framework_claude::ClaudeAgentBuilder;
use agent_framework_core::types::{Error, ErrorKind, JsonMap};
use agent_framework_core::{AgentExt, ApprovalQuestion, Tool};
use agent_framework_testkit::{in_time, tool};
use serde_json::{Value, json};

use crate::fake::{FakeClaude, calls, result, result_text};

type Seen = Arc<Mutex<Vec<JsonMap>>>;

/// A tool that writes down each run.
fn recorded(name: &str, argument: &str) -> (Tool, Seen) {
    let seen = Seen::default();
    let runs = Arc::clone(&seen);
    let run = move |arguments: &JsonMap| {
        runs.lock().unwrap().push(arguments.clone());
        "done".to_owned()
    };
    (tool(name, &[argument], run), seen)
}

/// The text that Claude gets for a call.
async fn call(
    tool: Tool,
    arguments: Value,
    set: impl FnOnce(ClaudeAgentBuilder) -> ClaudeAgentBuilder,
) -> String {
    let fake = FakeClaude::saying([
        calls("q-1", tool.name(), &arguments),
        result("s-1", &json!({})),
    ]);
    let agent = set(fake.builder().tools(tool)).build().unwrap();
    in_time(agent.run("Hi")).await.unwrap();
    result_text(&fake.answers()[0]).to_owned()
}

#[tokio::test]
async fn test_handler_denies_when_no_callback_configured() {
    let (dangerous, runs) = recorded("dangerous", "path");
    let text = call(
        dangerous.needs_approval(),
        json!({ "path": "/critical" }),
        |agent| agent,
    )
    .await;
    assert_eq!(runs.lock().unwrap().len(), 0);
    assert!(text.contains("requires human approval"), "{text}");
    assert!(
        text.contains("no on_function_approval callback is configured"),
        "{text}"
    );
}

#[tokio::test]
async fn test_handler_denies_when_callback_returns_false() {
    let (dangerous, runs) = recorded("dangerous", "path");
    let seen: Arc<Mutex<Vec<ApprovalQuestion>>> = Arc::default();
    let calls = Arc::clone(&seen);
    let deny = move |call| {
        calls.lock().unwrap().push(call);
        std::future::ready(Ok(false))
    };
    let arguments = json!({ "path": "/critical" });
    let text = call(dangerous.needs_approval(), arguments.clone(), |agent| {
        agent.on_function_approval(deny)
    })
    .await;
    assert_eq!(runs.lock().unwrap().len(), 0);
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].call.name, "dangerous");
    assert_eq!(
        Value::from(seen[0].call.arguments.as_ref().unwrap().to_map()),
        arguments
    );
    assert!(text.to_lowercase().contains("denied"), "{text}");
}

#[tokio::test]
async fn test_handler_executes_when_callback_returns_true() {
    let (guarded, runs) = recorded("guarded", "x");
    let approve = |_| std::future::ready(Ok(true));
    let text = call(guarded.needs_approval(), json!({ "x": "42" }), |agent| {
        agent.on_function_approval(approve)
    })
    .await;
    assert_eq!(text, "done");
    assert_eq!(runs.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn test_handler_supports_async_callback() {
    let (guarded, runs) = recorded("guarded", "x");
    let approve = async |_| {
        tokio::task::yield_now().await;
        Ok(true)
    };
    let approve = move |call| Box::pin(approve(call));
    let text = call(guarded.needs_approval(), json!({ "x": "7" }), |agent| {
        agent.on_function_approval(approve)
    })
    .await;
    assert_eq!(text, "done");
    assert_eq!(runs.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn test_callback_failure_denies_safely() {
    async fn boom(_: ApprovalQuestion) -> agent_framework_core::types::Result<bool> {
        Err(Error::new(ErrorKind::Other, "nope"))
    }
    async fn panics(_: ApprovalQuestion) -> agent_framework_core::types::Result<bool> {
        panic!("nope")
    }
    let (dangerous, runs) = recorded("dangerous", "x");
    let dangerous = dangerous.needs_approval();
    let failed = call(dangerous.clone(), json!({ "x": "1" }), |agent| {
        agent.on_function_approval(boom)
    })
    .await;
    let panicked = call(dangerous, json!({ "x": "1" }), |agent| {
        agent.on_function_approval(panics)
    })
    .await;
    assert_eq!(runs.lock().unwrap().len(), 0);
    for text in [failed, panicked] {
        assert!(text.to_lowercase().contains("denied"), "{text}");
    }
}

#[tokio::test]
async fn test_handler_does_not_invoke_callback_for_never_require() {
    let (safe, runs) = recorded("safe", "x");
    let never = |_| -> std::future::Ready<_> { panic!("nobody asks") };
    let text = call(safe, json!({ "x": "5" }), |agent| {
        agent.on_function_approval(never)
    })
    .await;
    assert_eq!(text, "done");
    assert_eq!(runs.lock().unwrap().len(), 1);
}
