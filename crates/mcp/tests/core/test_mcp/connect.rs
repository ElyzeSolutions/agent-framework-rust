//! How a connection opens, and what an error looks like.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{BoxFuture, Values};
use agent_framework_mcp::{
    LinkFacts, LinkSetup, McpConnector, McpError, McpLink, McpServer, McpServerBuilder,
    ServerCommand, Target,
};
use serde_json::json;

use super::{failure, tools};
use crate::support::fake::{FakeServer, prompt, tool};
use crate::support::names;
use crate::support::record::Recorder;

const SECRET: &str = "founder-secret-token";

async fn connect(server: &McpServer) -> Result<()> {
    server.connect(&Values::new()).await
}

/// A server that never answers a call. It says how long the program waited.
async fn wait_for_call(change: impl FnOnce(McpServerBuilder) -> McpServerBuilder) -> Duration {
    let fake = FakeServer::new().on_async("tools/call", |_| std::future::pending());
    let server = change(fake.builder()).build().unwrap();
    connect(&server).await.unwrap();
    let start = tokio::time::Instant::now();
    let values = Values::new();
    let call = server.call_tool("wait", JsonMap::new(), &values);
    let result = tokio::time::timeout(Duration::from_hours(48), call).await;
    if let Ok(result) = result {
        let error = result.unwrap_err();
        assert!(
            matches!(error.downcast_ref(), Some(McpError::TimedOut(_))),
            "{error}"
        );
    }
    start.elapsed()
}

#[tokio::test(start_paused = true)]
async fn test_connect_preserves_request_timeout_over_24_hours() {
    let limit = Duration::from_hours(25);
    assert_eq!(
        wait_for_call(|builder| builder.request_timeout(limit))
            .await
            .as_secs(),
        90_000
    );
}

#[tokio::test(start_paused = true)]
async fn test_connect_uses_default_read_timeout_when_request_timeout_is_omitted() {
    assert_eq!(wait_for_call(|builder| builder).await.as_secs(), 30);
}

#[tokio::test(start_paused = true)]
async fn test_connect_allows_disabling_request_timeout() {
    let waited = wait_for_call(|builder| builder.request_timeout(None)).await;
    assert_eq!(waited, Duration::from_hours(48));
}

#[test]
fn test_connect_revalidates_request_timeout_cleared_after_construction() {
    let fake = FakeServer::new();
    let builder = fake.builder().request_timeout(Duration::from_secs(60));
    let error = builder.request_timeout(Duration::ZERO).build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert_eq!(error.message(), "request_timeout must be positive or None.");
    assert_eq!(fake.connects(), 0);
}

#[tokio::test]
async fn test_connect_retains_and_close_clears_sdk_client() {
    let fake = FakeServer::new();
    let server = fake.server();
    let values = Values::new();
    for expected in 1..=2 {
        connect(&server).await.unwrap();
        connect(&server).await.unwrap();
        assert!(server.is_connected(&values).await.unwrap());
        assert_eq!(fake.connects(), expected);
        server.close().await;
        assert!(!server.is_connected(&values).await.unwrap());
    }
}

fn failing(text: &str) -> FakeServer {
    let fake = FakeServer::new();
    fake.fail_connect(McpError::Other(text.into()));
    fake
}

#[tokio::test]
async fn test_connect_session_creation_failure() {
    let error = connect(&failing("Client creation failed").server())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Tool);
    assert_eq!(
        error.message(),
        "Failed to create MCP session: Client creation failed"
    );
    let expected = McpError::Other("Client creation failed".into());
    assert_eq!(error.downcast_ref::<McpError>(), Some(&expected));
}

#[tokio::test]
async fn test_connect_initialization_failure_http_no_command() {
    for allow in [true, false] {
        let (recorder, _guard) = Recorder::start();
        let fake = failing(&format!("Server not ready: {SECRET}"));
        let server = fake.builder().traces_sensitive_data(allow).build().unwrap();
        let error = connect(&server).await.unwrap_err();
        assert!(error.message().contains("Failed to create MCP session"));
        // The program that calls gets the text, a log only when it is allowed.
        assert!(error.message().contains(SECRET));
        assert_eq!(recorder.everything().contains(SECRET), allow);
        assert!(!server.is_connected(&Values::new()).await.unwrap());
    }
}

#[tokio::test]
async fn test_connect_cleanup_on_transport_failure() {
    let fake = failing("Transport failed");
    let server = fake.server();
    connect(&server).await.unwrap_err();
    assert_eq!(fake.log(), ["connect failed"]);
    // Nothing of the failure stays: the next one works.
    connect(&server).await.unwrap();
    assert_eq!(fake.log(), ["connect failed", "connect 1"]);
}

#[tokio::test]
async fn test_connect_cleanup_on_transport_failure_http_uses_generic_message() {
    let fake = FakeServer::at(Target::Http {
        origin: "https://example.com".into(),
        host: "example.com".into(),
        port: 443,
    });
    fake.fail_connect(McpError::Other("Transport failed".into()));
    let error = connect(&fake.server()).await.unwrap_err();
    assert_eq!(
        error.message(),
        "Failed to create MCP session: Transport failed"
    );
}

#[tokio::test]
async fn test_connect_cancelled_error_during_transport_creation_stdio_raises_tool_exception() {
    let fake = FakeServer::at(Target::Process {
        command: "my-server".into(),
    });
    fake.fail_connect(McpError::Closed);
    let error = connect(&fake.server()).await.unwrap_err();
    let expected = "Failed to create MCP session for server 'my-server'";
    assert!(error.message().starts_with(expected), "{error}");
}

#[tokio::test]
async fn test_connect_cancelled_error_during_initialize_stdio_raises_tool_exception() {
    // There is no such program.
    let command = ServerCommand::new("/no/such/my-server").args(["--port", "8080"]);
    let server = McpServer::stdio("test", command).build().unwrap();
    let error = connect(&server).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Tool);
    let expected = "Failed to create MCP session for server '/no/such/my-server --port 8080': ";
    assert!(error.message().starts_with(expected), "{error}");
}

/// Never opens, and says when somebody gave up.
struct Endless(Arc<Mutex<bool>>);

struct GaveUp(Arc<Mutex<bool>>);

impl Drop for GaveUp {
    fn drop(&mut self) {
        *self.0.lock().unwrap() = true;
    }
}

impl McpConnector for Endless {
    fn target(&self) -> &Target {
        &Target::Other
    }

    fn connect(&self, _setup: LinkSetup) -> BoxFuture<'_, Result<Arc<dyn McpLink>, McpError>> {
        let guard = GaveUp(Arc::clone(&self.0));
        Box::pin(async move {
            let _guard = guard;
            std::future::pending().await
        })
    }
}

#[tokio::test(start_paused = true)]
async fn test_connect_genuine_cancellation_during_initialize_propagates() {
    let gave_up = Arc::new(Mutex::new(false));
    let connector = Arc::new(Endless(Arc::clone(&gave_up)));
    let server = McpServer::from_connector("test", connector)
        .build()
        .unwrap();
    let work = tokio::spawn({
        let server = server.clone();
        async move { connect(&server).await }
    });
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(!*gave_up.lock().unwrap());
    work.abort();
    assert!(work.await.unwrap_err().is_cancelled());
    assert!(*gave_up.lock().unwrap());
    // The lock is free again: the next connect starts and ends with its own limit.
    let error = connect(&server).await.unwrap_err();
    assert!(
        matches!(error.downcast_ref(), Some(McpError::TimedOut(_))),
        "{error}"
    );
}

#[test]
fn test_describe_error_keeps_plain_exception_message() {
    assert_eq!(McpError::Other("boom".into()).to_string(), "boom");
    assert_eq!(McpError::rpc(-32000, "boom").to_string(), "boom");
}

#[tokio::test]
async fn test_mcp_tool_aenter_wraps_unexpected_errors_and_closes() {
    let fake = FakeServer::new().on("tools/list", |_| Err(McpError::Other("boom".into())));
    let server = fake.server();
    assert_eq!(
        failure(connect(&server).await),
        "Failed to load tools: boom"
    );
    server.close().await;
    assert_eq!(fake.log(), ["connect 1", "close 1"]);
}

/// The levels that the server got from a program with this setting.
async fn levels(legacy: bool, logging: bool, level: Option<&str>) -> Vec<JsonMap> {
    let fake = if legacy {
        FakeServer::legacy()
    } else {
        FakeServer::new()
    };
    let fake = fake.on("logging/setLevel", |_| Ok(json!({})));
    fake.change_facts(|facts| facts.logging = logging);
    let mut builder = fake.builder().load_tools(false).load_prompts(false);
    if let Some(level) = level {
        builder = builder.log_level(level);
    }
    connect(&builder.build().unwrap()).await.unwrap();
    assert_eq!(fake.setup().log_level.as_deref(), level);
    fake.seen("logging/setLevel")
        .into_iter()
        .map(|seen| seen.params)
        .collect()
}

fn level(name: &str) -> Vec<JsonMap> {
    vec![crate::support::object(json!({ "level": name }))]
}

#[tokio::test]
async fn test_connect_sets_logging_level_when_logger_level_is_set() {
    assert_eq!(levels(true, true, Some("debug")).await, level("debug"));
}

#[tokio::test]
async fn test_connect_does_not_set_logging_level_when_logger_level_is_notset() {
    assert!(levels(true, true, None).await.is_empty());
}

#[tokio::test]
async fn test_connect_sets_logging_level_when_server_advertises_logging() {
    assert_eq!(levels(true, true, Some("info")).await, level("info"));
    assert!(levels(true, false, Some("info")).await.is_empty());
}

#[tokio::test]
async fn test_connect_does_not_use_legacy_logging_method_for_modern_server() {
    assert!(levels(false, true, Some("warning")).await.is_empty());
}

#[tokio::test]
async fn test_connect_handles_session_set_logging_level_exception() {
    for allow in [true, false] {
        let (recorder, _guard) = Recorder::start();
        let fake = FakeServer::legacy();
        fake.change_facts(|facts| facts.logging = true);
        let error = format!("Failed to configure logging: {SECRET}");
        fake.next("logging/setLevel", Err(McpError::rpc(-32603, error)));
        let builder = fake
            .builder()
            .log_level("info")
            .traces_sensitive_data(allow);
        connect(&builder.build().unwrap()).await.unwrap();
        let warnings = recorder.warnings();
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(
            warnings[0].contains("did not take the log level"),
            "{warnings:?}"
        );
        // The error of the framework names only the step, so the text of the server stays out of the log.
        assert!(!recorder.everything().contains(SECRET) || allow);
    }
}

#[tokio::test]
async fn test_connect_reinitializes_existing_session_and_loads_tools_and_prompts() {
    let fake = FakeServer::legacy()
        .with_tools([tool("one")])
        .with_prompts([prompt("two")]);
    let server = fake.server();
    connect(&server).await.unwrap();
    fake.drop_links();
    connect(&server).await.unwrap();
    assert_eq!(fake.connects(), 2);
    assert_eq!(
        (fake.count("tools/list"), fake.count("prompts/list")),
        (2, 2)
    );
    assert_eq!(names(&tools(&server).await), ["one", "two"]);
}

#[tokio::test]
async fn test_connect_skips_tools_and_prompts_when_server_does_not_advertise_capabilities() {
    let fake = FakeServer::legacy();
    fake.change_facts(|facts| (facts.tools, facts.prompts) = (false, false));
    let server = fake.builder().log_level("info").build().unwrap();
    connect(&server).await.unwrap();
    assert!(server.is_connected(&Values::new()).await.unwrap());
    assert!(tools(&server).await.is_empty());
    assert!(fake.methods().is_empty(), "{:?}", fake.methods());
}

#[tokio::test]
async fn test_connect_treats_missing_capabilities_as_unsupported() {
    let fake = FakeServer::new();
    fake.change_facts(|facts| *facts = LinkFacts::default());
    assert!(tools(&fake.server()).await.is_empty());
    assert!(fake.methods().is_empty(), "{:?}", fake.methods());
}

#[tokio::test]
async fn test_tool_stays_usable_after_a_failed_connect() {
    let fake = FakeServer::new();
    let sign_in = || McpError::SignInNeeded { challenge: None };
    fake.fail_connect(sign_in()).fail_connect(sign_in());
    let server = fake.server();
    for _ in 0..2 {
        let error: Error = connect(&server).await.unwrap_err();
        assert_eq!(error.downcast_ref(), Some(&sign_in()));
    }
    connect(&server).await.unwrap();
}

#[tokio::test]
async fn test_failed_connect_keeps_the_owner_when_a_session_is_live() {
    let fake = FakeServer::new();
    fake.next(
        "tools/list",
        Err(McpError::Other("loading tools failed".into())),
    );
    let server = fake.server();
    connect(&server).await.unwrap_err();
    // Only the list failed. The connection is good, and the next use takes it.
    assert!(server.is_connected(&Values::new()).await.unwrap());
    connect(&server).await.unwrap();
    assert_eq!(fake.connects(), 1);
}
