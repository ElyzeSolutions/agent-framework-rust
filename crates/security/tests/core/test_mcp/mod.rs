//! `core/tests/core/test_mcp.py`: the tests about security labels. The others are with the crate `mcp`.

mod errors;
mod nested;
mod persons;
mod prompts;
mod results;

use std::sync::Arc;

use agent_framework_core::types::Content;
use agent_framework_core::{Middleware, Tool, ToolCall, ToolError, from_fn};
use agent_framework_mcp::{McpServer, McpServerBuilder};
use agent_framework_security::{Integrity, LabelTracker, McpLabels, PolicyEnforcer, ServerLabels};
use serde_json::{Value, json};

use crate::server::{Server, tool};
use crate::test_security::guard::{Guard, named, restricted};
use crate::test_security::{call, output, run, text};

/// The program trusts the server and says that its results are public.
fn trusted() -> McpLabels {
    McpLabels::new().integrity(Integrity::Trusted)
}

fn believed() -> McpLabels {
    trusted().server_labels(ServerLabels::Authoritative)
}

/// A server with labels, and its tool `widget`.
struct Widget {
    server: Server,
    tool: Tool,
    /// It ends its connections when it is gone.
    _mcp: McpServer,
}

impl Widget {
    async fn new(labels: &McpLabels, answer: Value) -> Self {
        Self::built(labels, answer, |builder| builder).await
    }

    async fn built(
        labels: &McpLabels,
        answer: Value,
        change: impl FnOnce(McpServerBuilder) -> McpServerBuilder,
    ) -> Self {
        let server = Server::new([answer]);
        let mcp = labels.protect(change(server.builder())).build().unwrap();
        Self {
            tool: tool(&mcp, "widget").await,
            server,
            _mcp: mcp,
        }
    }

    /// Nothing of a result is kept for the program.
    async fn without_budget(labels: &McpLabels, answer: Value) -> Self {
        let change = |builder: McpServerBuilder| builder.max_host_payload_bytes(1);
        Self::built(labels, answer, change).await
    }
}

/// A tracker with a policy that shows untrusted results.
fn guard() -> Guard {
    Guard::new(PolicyEnforcer::new())
}

/// Runs a call and gives the error text that a program can show the model.
pub async fn fails(chain: &[Arc<dyn Middleware<ToolCall>>], call: &mut ToolCall) -> String {
    match run(chain, call).await {
        Err(ToolError::Failed(error)) => error.message().to_owned(),
        other => panic!("not a failure: {other:?}"),
    }
}

/// True when public data may still leave the conversation of the guard.
async fn may_send(guard: &Guard, policy: Value) -> bool {
    let (sink, seen) = restricted(policy);
    let end = guard.run(&mut named(&sink, json!({}), "sink")).await;
    let ran = seen.lock().unwrap().len() == 1;
    assert_eq!(end.is_ok(), ran);
    ran
}

/// A trusted tool that takes only public data.
fn public_sink() -> Value {
    json!({"source_integrity": "trusted", "max_allowed_confidentiality": "public"})
}

/// Middleware of the program that makes another text from the result.
fn projects(change: impl Fn(&str) -> String + Send + Sync + 'static) -> impl Middleware<ToolCall> {
    let change = Arc::new(change);
    from_fn(move |call: &mut ToolCall, next| {
        let change = Arc::clone(&change);
        Box::pin(async move {
            next.run(call).await?;
            let changed = change(text(&output(call)[0]));
            call.output = Some(vec![Content::text(changed)]);
            Ok(())
        })
    })
}

/// Middleware of the program that fails with the text of the result.
pub fn rejects() -> impl Middleware<ToolCall> {
    from_fn(move |call: &mut ToolCall, next| {
        Box::pin(async move {
            next.run(call).await?;
            let error = format!("parser rejected {}", text(&output(call)[0]));
            Err(ToolError::message(error))
        })
    })
}

/// Runs the tool behind a tracker.
async fn tracked(tracker: &Arc<LabelTracker>, tool: &Tool) -> ToolCall {
    let mut call = call(tool, json!({}));
    run(&[Arc::clone(tracker) as _], &mut call).await.unwrap();
    call
}
