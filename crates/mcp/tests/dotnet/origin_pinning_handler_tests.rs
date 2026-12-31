//! `OriginPinningHandlerTests.cs`: the headers of a person go to one origin only.
//!
//! .NET takes the headers out of a request to another origin. Here such a request does not go out at all.

use agent_framework_core::Values;
use agent_framework_mcp::McpServer;
use agent_framework_testkit::in_time;
use http::{HeaderMap, HeaderValue};
use serde_json::json;

use crate::support::http::{HttpServer, Response};

const TOKEN: &str = "Bearer test-credential";

/// Starts at `http://localhost:<port>/mcp`, which sends each request to `target`. Gives the tokens that came to `/other`.
async fn tokens_after(target: impl Fn(u16) -> String + Send + Sync + 'static) -> Vec<String> {
    let remote = HttpServer::start(move |request| {
        if request.path == "/mcp" {
            let host = request.header("host").unwrap();
            let port = host.rsplit(':').next().unwrap().parse().unwrap();
            return Response::status(307).with("location", &target(port));
        }
        request.result(json!({}))
    })
    .await;
    let mut headers = HeaderMap::new();
    headers.insert("authorization", HeaderValue::from_static(TOKEN));
    let url = format!("http://localhost:{}/mcp", remote.port);
    let server = McpServer::http("a", url).headers(headers).build().unwrap();
    // The answers say nothing useful, so the connection fails in each case. Only the way of the first request counts.
    let _ = in_time(server.connect(&Values::new())).await;
    let seen = remote.seen();
    assert_eq!(seen[0].path, "/mcp");
    assert_eq!(seen[0].header("authorization"), Some(TOKEN));
    let others = seen.iter().filter(|request| request.path == "/other");
    let token = |request: &crate::support::http::Request| {
        request
            .header("authorization")
            .unwrap_or_default()
            .to_owned()
    };
    others.map(token).collect()
}

#[tokio::test]
async fn is_same_origin_compares_scheme_host_and_port() {
    let same = [
        tokens_after(|port| format!("http://localhost:{port}/other")).await,
        // Capital letters in a host mean nothing.
        tokens_after(|port| format!("HTTP://LOCALHOST:{port}/other")).await,
    ];
    for tokens in same {
        assert!(!tokens.is_empty());
        assert!(tokens.iter().all(|token| token == TOKEN), "{tokens:?}");
    }
    // The same server gets nothing under another name or with another scheme.
    let others = [
        tokens_after(|port| format!("http://127.0.0.1:{port}/other")).await,
        tokens_after(|port| format!("https://localhost:{port}/other")).await,
        tokens_after(|port| format!("http://localhost.:{port}/other")).await,
    ];
    for tokens in others {
        assert_eq!(tokens, [""; 0]);
    }
    let second = HttpServer::start(|request| request.result(json!({}))).await;
    let target = format!("http://localhost:{}/other", second.port);
    assert_eq!(tokens_after(move |_| target.clone()).await, [""; 0]);
    assert!(second.seen().is_empty());
}
