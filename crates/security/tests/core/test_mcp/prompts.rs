//! A prompt of a server is a tool for the model.

use agent_framework_core::Tool;
use agent_framework_core::types::{Error, ErrorKind, JsonMap};
use agent_framework_mcp::{McpServer, McpServerBuilder};
use agent_framework_security::{Confidentiality, McpLabels, ServerLabels};
use serde_json::{Value, json};

use super::{fails, guard, projects, trusted};
use crate::server::{Server, ifc, invalid_label, invoke, label, label_on, tool};
use crate::test_security::guard::named;
use crate::test_security::{context_label, output, run, text};

async fn prompt(
    labels: &McpLabels,
    answer: &str,
    meta: Value,
    change: impl FnOnce(McpServerBuilder) -> McpServerBuilder,
) -> (McpServer, Tool) {
    let content = json!({"type": "text", "text": answer});
    let answer = json!({"messages": [{"role": "user", "content": content}], "_meta": meta});
    let server = Server::new([answer]).with_prompt();
    let mcp = labels.protect(change(server.builder())).build().unwrap();
    let tool = tool(&mcp, "summary").await;
    (mcp, tool)
}

#[tokio::test]
async fn test_generated_mcp_prompt_applies_ifc_after_all_parsers() {
    for is_custom in [false, true] {
        let change = |builder: McpServerBuilder| {
            if is_custom {
                builder.parse_prompt(|_| Ok("MCP prompt projection".into()))
            } else {
                builder
            }
        };
        let meta = ifc("trusted", "private");
        let (_mcp, tool) = prompt(&trusted(), "server prompt", meta, change).await;
        let guard = guard();
        let mut call = named(&tool, json!({}), "call");
        let chain = if is_custom {
            guard.before(projects(|text| format!("FunctionTool projection: {text}")))
        } else {
            guard.chain()
        };
        run(&chain, &mut call).await.unwrap();
        let expected = if is_custom {
            "FunctionTool projection: MCP prompt projection"
        } else {
            "server prompt"
        };
        let content = &output(&call)[0];
        assert_eq!(text(content), expected);
        assert_eq!(label_on(content)["integrity"], "trusted");
        assert_eq!(label_on(content)["confidentiality"], "private");
        let context = context_label(&guard.tracker);
        assert_eq!(context.confidentiality, Confidentiality::Private);
    }
}

#[tokio::test]
async fn test_generated_mcp_prompt_invalid_identity_ifc_fails_closed() {
    let meta = ifc("trusted", "user_identity");
    let (_mcp, tool) = prompt(&trusted(), "identity prompt", meta, |builder| builder).await;
    let contents = invoke(&tool).await;
    assert_eq!(label_on(&contents[0]), invalid_label());
}

#[tokio::test]
async fn test_generated_mcp_prompt_can_ignore_server_ifc() {
    let labels = trusted().server_labels(ServerLabels::Ignore);
    let meta = ifc("untrusted", "private");
    let (_mcp, tool) = prompt(&labels, "server prompt", meta, |builder| builder).await;
    let contents = invoke(&tool).await;
    assert_eq!(label_on(&contents[0]), label("trusted", "public"));
}

#[tokio::test]
async fn test_generated_mcp_prompt_parser_failure_preserves_ifc_label() {
    let rejects = |prompt: &JsonMap| {
        let detail = &prompt["messages"][0]["content"]["text"];
        let text = format!("prompt parser rejected {detail}");
        Err(Error::new(ErrorKind::InvalidValue, text))
    };
    let meta = ifc("trusted", "private");
    let change = |builder: McpServerBuilder| builder.parse_prompt(rejects);
    let (_mcp, tool) = prompt(&trusted(), "private prompt detail", meta, change).await;
    let guard = guard();
    let error = fails(&guard.chain(), &mut named(&tool, json!({}), "call")).await;
    assert!(error.contains("private prompt detail"));
    let context = context_label(&guard.tracker);
    assert_eq!(context.confidentiality, Confidentiality::Private);
}
