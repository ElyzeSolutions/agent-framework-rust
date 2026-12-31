mod approvals;
mod catalog;
mod failures;
mod sessions;

use std::sync::Arc;

use agent_framework_declarative::{DefaultMcpToolHandler, McpToolInvocation};
use agent_framework_testkit::in_time;
use serde_json::{Value, json};

use crate::support::mcp::McpSite;

fn remember(url: &str) -> McpToolInvocation {
    McpToolInvocation::new(url, "remember")
}

/// Waits until no session is open.
async fn all_ended(site: &McpSite) {
    let ended = async {
        while site.open_sessions() > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    };
    in_time(ended).await;
}

/// How a program chooses the servers of a handler.
const MODES: [&str; 3] = ["none", "fallback", "borrowed"];

/// A handler in one of the [`MODES`], and the calls of its function.
fn in_mode(site: &McpSite, mode: &'static str) -> (DefaultMcpToolHandler, Arc<Calls>) {
    use agent_framework_mcp::McpServer;

    let calls = Arc::new(Calls::default());
    let handler = site.handler();
    if mode == "none" {
        return (handler, calls);
    }
    let seen = Arc::clone(&calls);
    let handler = handler.choose_server(move |invocation| {
        seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let server = (mode == "borrowed").then(|| McpServer::http("own", invocation.server_url));
        async move { Ok(server) }
    });
    (handler, calls)
}

type Calls = std::sync::atomic::AtomicUsize;

/// A definition with one call of `remember`.
fn definition(site: &McpSite, fields: Value) -> Value {
    let mut action = json!({
        "kind": "InvokeMcpTool",
        "id": "remember",
        "serverUrl": site.url(),
        "toolName": "remember",
        "headers": {"X-Test": "same-config"},
    });
    let Value::Object(fields) = fields else {
        panic!("the fields must be an object")
    };
    action.as_object_mut().unwrap().extend(fields);
    json!({"name": "mcp", "actions": [action]})
}
