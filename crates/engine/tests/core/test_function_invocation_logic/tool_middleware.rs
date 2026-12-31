//! Middleware around a tool sees the arguments first and can repair them, answer itself or fail.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Content, JsonMap};
use agent_framework_core::{Middleware, MiddlewareSet, Tool, ToolCall, ToolError, from_fn};
use agent_framework_testkit::{FakeClient, Play, answer, options, say};
use serde_json::{Value, json};

#[derive(serde::Deserialize, schemars::JsonSchema)]
struct Count {
    count: i64,
}

/// A tool that gives its number back.
fn count_items() -> Tool {
    Tool::new("count_items", "", async |arguments: Count| {
        arguments.count.to_string()
    })
}

/// Calls the tool one time with these arguments. The result is its text and its error.
async fn run_with(
    tool: &Tool,
    arguments: Value,
    middleware: impl Middleware<ToolCall> + 'static,
) -> (String, Option<String>) {
    let call = Content::function_call("call-1", tool.name(), arguments.to_string());
    let client = FakeClient::new([answer(vec![call]), say("done")]);
    let play = Play::new(&client, options(std::slice::from_ref(tool)));
    let play = play.middleware(MiddlewareSet::new().with_tool(middleware));
    let response = play.whole().await.unwrap().response;
    let result = response.messages[1].contents[0]
        .as_function_result()
        .unwrap()
        .clone();
    (result.text().to_owned(), result.exception)
}

#[tokio::test]
async fn test_function_middleware_repairs_raw_arguments_before_validation() {
    let seen: Arc<Mutex<Vec<JsonMap>>> = Arc::default();
    let log = Arc::clone(&seen);
    let repair = from_fn(move |call: &mut ToolCall, next| {
        log.lock().unwrap().push(call.arguments.clone());
        Box::pin(async move {
            let text = call.arguments.remove("count_text").unwrap();
            let count: i64 = text.as_str().unwrap().parse()?;
            call.arguments.insert("count".to_owned(), count.into());
            next.run(call).await?;
            assert_eq!(json!(call.arguments), json!({"count": 3}));
            Ok(())
        })
    });
    let tool = count_items();
    let (text, _) = run_with(&tool, json!({"count_text": "3"}), repair).await;
    assert_eq!(json!(*seen.lock().unwrap()), json!([{"count_text": "3"}]));
    assert_eq!((tool.call_count(), text.as_str()), (1, "3"));
}

#[tokio::test]
async fn test_function_middleware_can_short_circuit_before_argument_validation() {
    let short = from_fn(|call: &mut ToolCall, _| {
        Box::pin(async move {
            assert_eq!(json!(call.arguments), json!({"wrong_name": "not-an-int"}));
            call.output = Some(vec![Content::text("handled by middleware")]);
            Ok(())
        })
    });
    let tool = count_items();
    let end = run_with(&tool, json!({"wrong_name": "not-an-int"}), short).await;
    assert_eq!(tool.call_count(), 0);
    assert_eq!(end, ("handled by middleware".to_owned(), None));
}

#[tokio::test]
async fn test_invalid_arguments_produced_by_middleware_keep_argument_error_contract() {
    let spoil = from_fn(|call: &mut ToolCall, next| {
        Box::pin(async move {
            call.arguments
                .insert("count".to_owned(), json!("not-an-int"));
            next.run(call).await
        })
    });
    let (text, error) = run_with(&count_items(), json!({"count": 1}), spoil).await;
    assert_eq!(text, "Error: Argument parsing failed.");
    assert_ne!(error, None);
}

#[tokio::test]
async fn test_middleware_type_error_remains_function_error() {
    let fail = from_fn(|_: &mut ToolCall, _| {
        Box::pin(async { Err(ToolError::message("middleware failed")) })
    });
    let tool = count_items();
    let end = run_with(&tool, json!({"count": 1}), fail).await;
    let expected = (
        "Error: Function failed.".to_owned(),
        Some("middleware failed".to_owned()),
    );
    assert_eq!((tool.call_count(), end), (0, expected));
}

/// A number that remembers how often somebody read it from arguments.
#[derive(schemars::JsonSchema)]
#[schemars(transparent)]
struct Tracked(i64);

static READS: AtomicUsize = AtomicUsize::new(0);

impl<'de> serde::Deserialize<'de> for Tracked {
    fn deserialize<D: serde::Deserializer<'de>>(source: D) -> Result<Self, D::Error> {
        READS.fetch_add(1, Ordering::Relaxed);
        i64::deserialize(source).map(Self)
    }
}

#[tokio::test]
async fn test_function_middleware_keeps_normalized_arguments_for_valid_calls() {
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct Arguments {
        count: Tracked,
    }
    let run = async |arguments: Arguments| arguments.count.0.to_string();
    let tool = Tool::new("count_items", "", run);
    let seen: Arc<Mutex<Vec<JsonMap>>> = Arc::default();
    let log = Arc::clone(&seen);
    let observe = from_fn(move |call: &mut ToolCall, next| {
        log.lock().unwrap().push(call.arguments.clone());
        Box::pin(async move { next.run(call).await })
    });
    let (text, error) = run_with(&tool, json!({"count": "3"}), observe).await;
    assert_eq!((text.as_str(), error), ("3", None));
    assert_eq!(json!(*seen.lock().unwrap()), json!([{"count": 3}]));
    // One time for the check before the middleware, and one time for the tool. A third read would be a second check.
    assert_eq!(READS.load(Ordering::Relaxed), 2);
}
