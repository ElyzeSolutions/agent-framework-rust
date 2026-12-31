//! The plain value of a tool.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use agent_framework_core::{Json, Tool, ToolContext, ToolError};
use serde_json::{Value, json};

use super::{Nothing, Numbers, call, map};

async fn raw(tool: &Tool, arguments: Value) -> Result<Value, ToolError> {
    tool.invoke_raw(map(arguments), ToolContext::default())
        .await
}

fn make_dict() -> Tool {
    Tool::new("make_dict", "Returns a dict.", async |_: Nothing| {
        Json(json!({"a": 1}))
    })
}

#[tokio::test]
async fn test_invoke_skip_parsing_returns_native_value() {
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct Input {
        city: String,
    }
    #[derive(serde::Serialize)]
    struct Weather {
        city: String,
        temperature_c: f64,
        conditions: &'static str,
    }
    let tool = Tool::new("get_weather", "Get the weather.", async |input: Input| {
        Json(Weather {
            city: input.city,
            temperature_c: 21.5,
            conditions: "partly cloudy",
        })
    });
    assert_eq!(
        raw(&tool, json!({"city": "Seattle"})).await.unwrap(),
        json!({"city": "Seattle", "temperature_c": 21.5, "conditions": "partly cloudy"})
    );
}

#[tokio::test]
async fn test_invoke_skip_parsing_awaits_async_functions() {
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct Input {
        x: i64,
    }
    let tool = Tool::new("slow", "Async tool.", async |input: Input| {
        tokio::task::yield_now().await;
        input.x * 2
    });
    assert_eq!(raw(&tool, json!({"x": 21})).await.unwrap(), json!(42));
}

#[tokio::test]
async fn test_invoke_skip_parsing_bypasses_configured_result_parser() {
    let calls = Arc::new(AtomicU32::new(0));
    let counter = Arc::clone(&calls);
    let tool = make_dict().with_result_parser(move |_| {
        counter.fetch_add(1, Ordering::Relaxed);
        "PARSED"
    });
    assert_eq!(raw(&tool, json!({})).await.unwrap(), json!({"a": 1}));
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    assert_eq!(call(&tool, json!({})).await.unwrap(), "PARSED");
    assert_eq!(calls.load(Ordering::Relaxed), 1);
}

/// Python has a setting of the tool for the raw value, because one method returns both. In Rust the caller chooses the method, so each
/// tool gives its raw value without a setting.
#[tokio::test]
async fn test_constructor_skip_parsing_sentinel_returns_raw_by_default() {
    let tool = make_dict();
    assert_eq!(raw(&tool, json!({})).await.unwrap(), json!({"a": 1}));
    assert_eq!(call(&tool, json!({})).await.unwrap(), r#"{"a": 1}"#);
}

#[tokio::test]
async fn test_invoke_skip_parsing_validates_arguments() {
    let tool = Tool::new("adder", "Add.", async |input: Numbers| input.x + input.y);
    let result = raw(&tool, json!({"x": "not-an-int", "y": 1})).await;
    assert!(matches!(result, Err(ToolError::InvalidArguments(_))));
    assert_eq!(tool.call_count(), 0);
}

#[tokio::test]
async fn test_invoke_skip_parsing_raises_for_declaration_only_tool() {
    let tool = Tool::declaration("dummy", "declaration only", json!({"required": ["x"]}));
    let Err(ToolError::Refused(text)) = raw(&tool, json!({})).await else {
        panic!("a declaration ran");
    };
    assert_eq!(
        text,
        "Function 'dummy' is declaration only and cannot be invoked."
    );
}
