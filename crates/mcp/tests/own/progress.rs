//! How far a call is: only its own notices count, in their order, and they do not slow it.

use agent_framework_core::types::JsonMap;
use agent_framework_core::{Progress, ToolContext, Values};
use agent_framework_mcp::{CallProgress, McpServer, ServerCommand};
use agent_framework_testkit::in_time;
use serde_json::{Value, json};

use crate::support::fake::{FakeServer, prompt, text_result, tool};
use crate::support::http::{HttpServer, legacy_start};
use crate::support::process::SCRIPT;
use crate::support::{find, run_with, text};

/// Tells one notice, and gives what the reader of the run gets of it.
async fn heard(
    progress: &CallProgress,
    reader: &Progress,
    done: f64,
    total: Option<f64>,
    message: Option<&str>,
) -> Option<Value> {
    let mut reader = reader.reader();
    progress.tell(done, total, message);
    tokio::select! {
        biased;
        value = reader.next() => value,
        () = std::future::ready(()) => None,
    }
}

#[tokio::test]
async fn a_number_that_goes_back_does_not_count() {
    let reader = Progress::default();
    let progress = CallProgress::new(reader.clone());
    let first = heard(&progress, &reader, 1.0, Some(3.0), Some("Reading")).await;
    assert_eq!(
        first,
        Some(json!({"progress": 1.0, "total": 3.0, "message": "Reading"}))
    );
    let second = heard(&progress, &reader, 2.5, None, None).await;
    assert_eq!(second, Some(json!({"progress": 2.5})));
    for old in [1.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(heard(&progress, &reader, old, None, None).await, None);
    }
    // A new text for the same number is news, and a total without a value is none.
    let same = heard(&progress, &reader, 2.5, Some(f64::NAN), Some("Writing")).await;
    assert_eq!(same, Some(json!({"progress": 2.5, "message": "Writing"})));
}

#[tokio::test]
async fn a_long_text_of_the_server_is_cut() {
    let reader = Progress::default();
    let progress = CallProgress::new(reader.clone());
    let long = "é".repeat(5000);
    let value = heard(&progress, &reader, 1.0, None, Some(&long))
        .await
        .unwrap();
    assert_eq!(value["message"].as_str().unwrap().chars().count(), 1000);
}

/// The server starts again with small numbers when it gets the answers to its questions.
#[tokio::test]
async fn each_request_of_a_call_counts_from_the_start() {
    let fake = FakeServer::new();
    let fake = fake.with_tools([tool("a")]).with_prompts([prompt("p")]);
    let asker = fake.clone();
    let fake = fake.on("tools/call", move |params| {
        if params.contains_key("requestState") {
            asker.listener().tell(1.0, None, None);
            return Ok(text_result("done"));
        }
        asker.listener().tell(9.0, None, None);
        Ok(json!({"resultType": "input_required", "requestState": "s"}))
    });
    let server = fake.server();
    let tools = server.tools(&Values::new(), None).await.unwrap();
    let context = ToolContext::default();
    let mut news = context.progress.reader();
    let result = in_time(run_with(find(&tools, "a"), json!({}), context)).await;
    assert_eq!(text(&result.unwrap()), "done");
    assert_eq!(fake.count_listeners(), 2);
    assert_eq!(in_time(news.next()).await, Some(json!({"progress": 1.0})));

    // Nobody listens to a prompt, or to a call of the program.
    in_time(run_with(
        find(&tools, "p"),
        json!({}),
        ToolContext::default(),
    ))
    .await
    .unwrap_err();
    server
        .call_tool("a", JsonMap::new(), &Values::new())
        .await
        .unwrap();
    assert_eq!(fake.count_listeners(), 2);
}

/// Runs the tool of a process that sends this many notices, and gives the last value.
async fn last_of(protocol: &str, notices: &str) -> Value {
    let command = ServerCommand::new("sh");
    let command = command.args(["-c", SCRIPT, "server", protocol, "tells", notices]);
    let server = McpServer::stdio("test", command).build().unwrap();
    let tools = in_time(server.tools(&Values::new(), None)).await.unwrap();
    let context = ToolContext::default();
    let progress = context.progress.clone();
    let mut news = progress.reader();
    let result = in_time(run_with(find(&tools, "greet"), json!({}), context)).await;
    assert_eq!(text(&result.unwrap()), "Hello!");
    in_time(server.close()).await;
    progress.close();
    let last = in_time(news.next()).await.expect("no notice came");
    assert_eq!(in_time(news.next()).await, None);
    last
}

/// The script also tells something for a call that does not exist. Nobody hears it.
#[tokio::test]
async fn a_process_tells_how_far_its_call_is() {
    for protocol in ["legacy", "modern"] {
        let last = last_of(protocol, "2").await;
        let expected = json!({"progress": 2.0, "total": 2.0, "message": "step 2"});
        assert_eq!(last, expected);
    }
}

/// The SDK can give the notices in another order. The largest number still is the last one.
#[tokio::test]
async fn many_notices_do_not_stop_a_call() {
    let last = last_of("legacy", "3000").await;
    assert_eq!(last["progress"], 3000.0);
}

/// Some servers leave out the content of an empty result.
#[tokio::test]
async fn a_result_without_content_is_a_result() {
    for result in [
        json!({}),
        json!({"resultType": "complete"}),
        json!({"_meta": {"a": 1}}),
        json!({"resultType": "complete", "_meta": {"a": 1}}),
    ] {
        let answer = result.clone();
        let http = HttpServer::start(move |request| {
            legacy_start(request).unwrap_or_else(|| match request.rpc() {
                "tools/list" => request.result(json!({"tools": [tool("a")]})),
                _ => request.result(answer.clone()),
            })
        })
        .await;
        let server = McpServer::http("test", http.url()).build().unwrap();
        let values = Values::new();
        let raw = in_time(server.call_tool_raw("a", JsonMap::new(), &values)).await;
        assert_eq!(raw.unwrap().get("_meta"), result.get("_meta"), "{result}");
        in_time(server.close()).await;
    }
    // Another field makes it something that is no result of a tool.
    let http = HttpServer::start(|request| {
        legacy_start(request).unwrap_or_else(|| match request.rpc() {
            "tools/list" => request.result(json!({"tools": [tool("a")]})),
            _ => request.result(json!({"_meta": {}, "other": 1})),
        })
    })
    .await;
    let server = McpServer::http("test", http.url()).build().unwrap();
    let values = Values::new();
    let raw = in_time(server.call_tool_raw("a", JsonMap::new(), &values)).await;
    raw.unwrap_err();
    in_time(server.close()).await;
}
