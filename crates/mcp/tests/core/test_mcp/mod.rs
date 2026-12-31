//! `test_mcp.py`

mod approval;
mod arguments;
mod cache;
mod calls;
mod connect;
mod contents;
mod given;
mod headers;
mod host;
mod http;
mod in_loop;
mod lists;
mod names;
mod notices;
mod on_demand;
mod prompts;
mod questions;
mod reconnect;
mod refresh;
mod results;
mod sampling;
mod stdio;

use agent_framework_core::types::{ErrorKind, Result};
use agent_framework_core::{Tool, Values};
use agent_framework_mcp::{McpServer, RemoteTool};
use std::sync::Arc;

/// Lets all work in the background end. The clock of the test must be paused.
async fn settle() {
    tokio::time::sleep(std::time::Duration::from_millis(1)).await;
}

async fn tools(server: &McpServer) -> Vec<Tool> {
    server.tools(&Values::new(), None).await.unwrap()
}

/// Loads the lists again and gives the tools.
async fn reload(server: &McpServer) -> Result<Vec<Tool>> {
    server.reload(&Values::new()).await?;
    server.tools(&Values::new(), None).await
}

/// All that the server lists, also what the settings leave out.
async fn remote(server: &McpServer) -> Vec<Arc<RemoteTool>> {
    server.remote_tools(&Values::new()).await.unwrap()
}

/// The error of a call that must fail while it runs.
#[track_caller]
fn failure<T: std::fmt::Debug>(result: Result<T>) -> String {
    let error = result.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ToolExecution, "{error}");
    error.message().to_owned()
}
