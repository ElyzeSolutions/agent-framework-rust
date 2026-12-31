//! What a run sees of its spans: they end with the run, the server knows the place of its call, and the switch of the run counts.

use std::time::Duration;

use agent_framework_core::Values;
use agent_framework_core::types::JsonMap;
use agent_framework_mcp::McpServer;
use agent_framework_testkit::{Recorder, sensitive_values};
use serde_json::{Value, json};
use tracing::Instrument as _;

use crate::support::fake::{FakeServer, text_result, tool};
use crate::support::http::{Request, speak};

const LIMIT: Duration = Duration::from_secs(20);

fn answer(request: &Request) -> Value {
    match request.rpc() {
        "tools/list" => {
            json!({"tools": [{"name": "greet", "inputSchema": {"type": "object", "properties": {}}}]})
        }
        "tools/call" => json!({"content": [{"type": "text", "text": "Hello!"}], "isError": false}),
        _ => json!({}),
    }
}

/// The SDK keeps the span in which a connection opened. It must not be the one of the run: it would end with the connection.
#[tokio::test]
async fn the_span_of_a_run_ends_while_the_connection_stays_open() {
    for is_legacy in [true, false] {
        let recording = Recorder::start();
        let remote = speak(is_legacy, json!({"tools": {}}), answer).await;
        let server = McpServer::http("a", remote.url()).build().unwrap();
        let values = Values::new();
        let call = async {
            let result = server.call_tool("greet", JsonMap::new(), &values).await;
            result.unwrap();
        };
        let run = tracing::info_span!("run");
        let call = call.instrument(run);
        tokio::time::timeout(LIMIT, call).await.unwrap();
        for name in ["run", "initialize", "tools/list", "tools/call greet"] {
            let spans = recording.spans();
            let span = spans.iter().find(|span| span.name == name);
            assert!(span.unwrap().is_closed, "{name}, legacy: {is_legacy}");
        }
        server.close().await;
    }
}

#[tokio::test]
async fn the_server_gets_the_place_of_the_call_in_the_trace() {
    let recording = Recorder::start();
    let telemetry = recording.telemetry(&[]).unwrap();
    let fake = FakeServer::new().with_tools([tool("greet")]);
    let server = fake.builder().build().unwrap();
    let values = Values::new().with(telemetry);
    let result = server.call_tool("greet", JsonMap::new(), &values).await;
    result.unwrap();
    let spans = recording.spans();
    let span = spans.iter().find(|span| span.name == "tools/call greet");
    let place = span.unwrap().trace_context().traceparent;
    let call = fake.last("tools/call");
    assert_eq!(call["_meta"], json!({"traceparent": place}));

    // Without telemetry there is no place.
    let result = server
        .call_tool("greet", JsonMap::new(), &Values::new())
        .await;
    result.unwrap();
    assert_eq!(fake.last("tools/call").get("_meta"), None);
}

#[tokio::test]
async fn the_switch_of_the_run_counts_for_the_text_of_a_failed_tool() {
    for (values, is_there) in [(sensitive_values(), true), (Values::new(), false)] {
        let recording = Recorder::start();
        let mut failed = text_result("a private text");
        failed["isError"] = true.into();
        let fake = FakeServer::new().with_tools([tool("greet")]);
        fake.next("tools/call", Ok(failed));
        let server = fake.builder().build().unwrap();
        let _error = server.call_tool("greet", JsonMap::new(), &values).await;
        let spans = recording.spans();
        let span = spans.iter().find(|span| span.name == "tools/call greet");
        let text = span.unwrap().get("otel.status_description");
        assert_eq!(text.is_some_and(|text| text.contains("private")), is_there);
    }
}
