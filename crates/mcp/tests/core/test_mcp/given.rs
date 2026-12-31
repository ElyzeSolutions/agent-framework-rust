//! A connection that the program opened itself.

use std::sync::Arc;

use agent_framework_core::Values;
use agent_framework_core::types::{JsonMap, Result};
use agent_framework_mcp::{
    CallHeaders, McpError, McpLink as _, McpRequest, McpServer, NamedRequest,
};
use http::HeaderMap;

use super::{failure, reload, tools};
use crate::support::fake::{FakeServer, text_result, tool};
use crate::support::{names, text};

const OWNED: &str = "caller-owned and cannot be recreated";

fn eras() -> [FakeServer; 2] {
    [FakeServer::new(), FakeServer::legacy()]
}

#[tokio::test]
async fn test_mcp_tool_reuses_supplied_client() {
    for fake in eras() {
        let fake = fake.with_tools([tool("greet")]);
        let fake = fake.on("tools/call", |_| Ok(text_result("Hello!")));
        let link = fake.given_link();
        let server = McpServer::from_link("test", Arc::<_>::clone(&link) as _)
            .build()
            .unwrap();
        let values = Values::new();
        let facts = server.facts(&values).await.unwrap();
        assert_eq!(facts.protocol_version, link.facts().protocol_version);
        assert_eq!(names(&tools(&server).await), ["greet"]);
        let result = server
            .call_tool("greet", JsonMap::new(), &values)
            .await
            .unwrap();
        assert_eq!(text(&result), "Hello!");
        server.close().await;
        // Our part is closed. The connection of the program still works.
        assert!(!link.is_closed());
        let request = NamedRequest {
            name: "greet".into(),
            ..NamedRequest::default()
        };
        link.request(McpRequest::CallTool(request)).await.unwrap();
        assert_eq!(fake.log(), ["connect 1"]);
    }
}

#[tokio::test]
async fn test_mcp_tool_reset_preserves_supplied_client() {
    let fake = FakeServer::new().with_tools([tool("greet")]);
    let server = fake.over_given_link().build().unwrap();
    tools(&server).await;
    server.close().await;
    assert_eq!(names(&tools(&server).await), ["greet"]);
    assert_eq!(fake.log(), ["connect 1"]);
}

struct Always(HeaderMap);
impl agent_framework_mcp::Credentials for Always {
    fn headers<'a>(
        &'a self,
        _values: &'a Values,
    ) -> agent_framework_core::BoxFuture<'a, Result<CallHeaders>> {
        Box::pin(async { Ok(CallHeaders::new(self.0.clone())) })
    }
}

#[tokio::test]
async fn test_caller_supplied_session_remains_uncached() {
    let fake = FakeServer::new().with_tools([tool("uncached")]);
    let server = fake.over_given_link().build().unwrap();
    tools(&server).await;
    assert_eq!(names(&reload(&server).await.unwrap()), ["uncached"]);
    assert_eq!(fake.count("tools/list"), 2);
}

#[test]
fn test_mcp_streamable_http_rejects_header_provider_with_supplied_client() {
    let headers = || HeaderMap::from_iter([("x-key".parse().unwrap(), "1".parse().unwrap())]);
    let fake = FakeServer::new();
    let with_headers = fake.over_given_link().headers(headers());
    let with_credentials = fake
        .over_given_link()
        .credentials(Arc::new(Always(headers())));
    for builder in [with_headers, with_credentials] {
        let error = builder.build().unwrap_err();
        assert!(
            error.message().contains("Headers and credentials need"),
            "{error}"
        );
    }
}

#[tokio::test]
async fn test_caller_owned_connection_loss_during_discovery_does_not_reconnect() {
    for fake in eras() {
        for method in ["tools/list", "prompts/list"] {
            let before = fake.count(method);
            fake.next(method, Err(McpError::Closed));
            let server = fake.over_given_link().build().unwrap();
            let connects = fake.connects();
            let text = failure(server.connect(&Values::new()).await);
            assert!(text.contains(OWNED), "{text}");
            assert_eq!(
                (fake.count(method), fake.connects()),
                (before + 1, connects)
            );
        }
    }
}

/// What a reload says when the old server does not answer a ping.
async fn after_ping(error: McpError) -> (FakeServer, String) {
    let fake = FakeServer::legacy();
    let server = fake.over_given_link().build().unwrap();
    tools(&server).await;
    fake.next("ping", Err(error));
    let text = failure(reload(&server).await);
    assert_eq!((fake.count("ping"), fake.connects()), (1, 1));
    (fake, text)
}

#[tokio::test]
async fn test_caller_owned_connection_loss_during_liveness_check_does_not_reconnect() {
    let (_, text) = after_ping(McpError::Closed).await;
    assert!(text.contains(OWNED), "{text}");
}

#[tokio::test]
async fn test_ambiguous_caller_owned_liveness_failure_does_not_require_replacement() {
    let errors = [
        McpError::rpc(-32000, "server busy"),
        McpError::Other("temporary".into()),
    ];
    for error in errors {
        let (fake, text) = after_ping(error).await;
        assert!(text.contains("liveness check failed"), "{text}");
        assert_eq!(fake.count("tools/list"), 1);
    }
}

#[tokio::test]
async fn test_modern_caller_owned_liveness_check_does_not_ping() {
    let fake = FakeServer::new();
    let server = fake.over_given_link().build().unwrap();
    tools(&server).await;
    reload(&server).await.unwrap();
    assert_eq!(fake.count("ping"), 0);
}

#[tokio::test]
async fn test_caller_owned_connection_loss_during_tool_call_does_not_reconnect() {
    for fake in eras() {
        let fake = fake.on("tools/call", |_| Err(McpError::Closed));
        let server = fake.over_given_link().build().unwrap();
        let text = failure(
            server
                .call_tool("mutating", JsonMap::new(), &Values::new())
                .await,
        );
        assert!(text.contains(OWNED), "{text}");
        assert_eq!((fake.count("tools/call"), fake.connects()), (1, 1));
    }
}

#[tokio::test]
async fn test_caller_owned_connection_loss_during_prompt_call_does_not_reconnect() {
    for fake in eras() {
        let fake = fake.on("prompts/get", |_| Err(McpError::Closed));
        let server = fake.over_given_link().build().unwrap();
        let text = failure(
            server
                .get_prompt("test", JsonMap::new(), &Values::new())
                .await,
        );
        assert!(text.contains(OWNED), "{text}");
        assert_eq!((fake.count("prompts/get"), fake.connects()), (1, 1));
    }
}
