//! The limit of failures.

use std::num::NonZeroU32;

use agent_framework_core::types::JsonMap;
use agent_framework_core::{Tool, ToolContext, ToolError};
use serde_json::{Value, json};

/// Calls a tool that always fails two times: the first call reaches the code, the second one does not.
async fn check_limit(tool: Tool, is_raw: bool) {
    let tool = tool.max_failures(NonZeroU32::MIN);
    let call = async || {
        let (arguments, context) = (JsonMap::new(), ToolContext::default());
        if is_raw {
            return tool.invoke_raw(arguments, context).await;
        }
        tool.invoke(arguments, context).await.map(|_| Value::Null)
    };
    let Err(ToolError::Failed(error)) = call().await else {
        panic!("the tool did not fail");
    };
    assert_eq!(error.message(), "boom");
    assert_eq!((tool.call_count(), tool.failure_count()), (1, 1));
    let Err(ToolError::Refused(text)) = call().await else {
        panic!("the tool ran again");
    };
    assert!(text.contains("maximum exception limit"), "{text}");
    assert_eq!((tool.call_count(), tool.failure_count()), (1, 1));
}

async fn boom() -> Result<String, ToolError> {
    tokio::task::yield_now().await;
    Err(ToolError::message("boom"))
}

#[tokio::test]
async fn test_async_tool_exception_limit_counts_awaited_failures() {
    let fail = async |_: JsonMap, _| boom().await;
    let tool = Tool::with_schema("failing_async_tool", "", json!({}), fail);
    check_limit(tool, true).await;
}

#[tokio::test]
async fn test_direct_async_tool_exception_limit_counts_awaited_failures() {
    let fail = async |_: JsonMap, _| boom().await;
    let tool = Tool::with_schema("failing_direct_async_tool", "", json!({}), fail);
    check_limit(tool, false).await;
}

/// A function that is not async and returns a future.
#[tokio::test]
async fn test_sync_awaitable_tool_exception_limit_counts_awaited_failures() {
    let fail = |_: JsonMap, _: ToolContext| boom();
    let tool = Tool::with_schema("failing_sync_awaitable_tool", "", json!({}), fail);
    check_limit(tool, true).await;
}
