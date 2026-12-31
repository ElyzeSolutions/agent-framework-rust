//! Rules of the protocol that no test of Python and .NET has: questions, headers from arguments, tasks and results with a schema.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agent_framework_core::types::{Content, Error, JsonMap, Result};
use agent_framework_core::{BoxFuture, Values};
use agent_framework_mcp::{McpError, McpServer, Sampling, SamplingApproval, TaskOptions};
use agent_framework_testkit::in_time;
use serde_json::{Value, json};
use tokio::sync::Barrier;

use crate::support::fake::{FakeServer, text_result, tool, tool_with};
use crate::support::http::{HttpServer, Request, Response, legacy_start};
use crate::support::model::FakeModel;
use crate::support::text;

async fn call(server: &McpServer, name: &str) -> Result<Vec<Content>> {
    let values = Values::new();
    in_time(server.call_tool(name, JsonMap::new(), &values)).await
}

fn cause(error: &Error) -> &McpError {
    error.downcast_ref().expect("an error of this crate")
}

fn sampling_question() -> Value {
    json!({"method": "sampling/createMessage", "params": {"messages": [], "maxTokens": 10}})
}

fn asks(questions: Value) -> Value {
    json!({"resultType": "input_required", "inputRequests": questions, "requestState": "state"})
}

// ---- Questions ----

/// Each request has the limit, and not all of them together. Between two requests a model or a person can take long.
#[tokio::test(start_paused = true)]
async fn the_time_limit_is_for_each_request_and_not_for_the_questions() {
    const LIMIT: Duration = Duration::from_secs(30);
    for (seconds, is_late) in [(20, false), (31, true)] {
        let requests = AtomicUsize::new(0);
        let fake = FakeServer::new().with_tools([tool("a")]);
        let fake = fake.on_async("tools/call", move |_| {
            let round = requests.fetch_add(1, Ordering::SeqCst);
            async move {
                if round == 2 {
                    return Ok(text_result("done"));
                }
                tokio::time::sleep(Duration::from_secs(seconds)).await;
                Ok(asks(json!({"q": {"method": "roots/list"}})))
            }
        });
        let server = fake.builder().request_timeout(LIMIT).build().unwrap();
        let result = server.call_tool("a", JsonMap::new(), &Values::new()).await;
        if is_late {
            assert_eq!(*cause(&result.unwrap_err()), McpError::TimedOut(LIMIT));
        } else {
            assert_eq!(text(&result.unwrap()), "done");
        }
    }
}

struct Slow;

impl SamplingApproval for Slow {
    fn approve<'a>(&'a self, _request: &'a JsonMap) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async {
            tokio::time::sleep(Duration::from_mins(10)).await;
            Ok(true)
        })
    }
}

#[tokio::test(start_paused = true)]
async fn a_person_may_think_longer_than_a_request_may_take() {
    let fake = FakeServer::new().with_tools([tool("a")]);
    fake.next("tools/call", Ok(asks(json!({"q": sampling_question()}))));
    let sampling = Sampling::new(FakeModel::text("yes").client()).approve_with(Slow);
    let server = fake.builder().sampling(sampling);
    let server = server.request_timeout(Duration::from_secs(30));
    let server = server.build().unwrap();
    let result = server.call_tool("a", JsonMap::new(), &Values::new()).await;
    assert_eq!(text(&result.unwrap()), "ok");
}

/// Ten rounds of answers are allowed. After them nobody asks the model for an answer that does not go out.
#[tokio::test]
async fn a_server_that_always_asks_gets_ten_answers() {
    for end in [10, 11] {
        let requests = AtomicUsize::new(0);
        let fake = FakeServer::new().with_tools([tool("a")]);
        let fake = fake.on("tools/call", move |_| {
            if requests.fetch_add(1, Ordering::SeqCst) == end {
                return Ok(text_result("done"));
            }
            Ok(asks(json!({"q": sampling_question()})))
        });
        let model = FakeModel::text("again");
        let sampling = Sampling::new(model.client()).approve_with(|_: &JsonMap| true);
        let server = fake.builder().sampling(sampling).build().unwrap();
        let result = call(&server, "a").await;
        if end == 10 {
            assert_eq!(text(&result.unwrap()), "done");
        } else {
            let error = result.unwrap_err();
            assert!(error.message().contains("10 rounds"), "{error}");
        }
        assert_eq!(fake.count("tools/call"), 11);
        assert_eq!(model.requests().len(), 10);
    }
}

/// Two approvals that each wait for the other one.
struct Both(Barrier);

impl SamplingApproval for Both {
    fn approve<'a>(&'a self, _request: &'a JsonMap) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async {
            self.0.wait().await;
            Ok(true)
        })
    }
}

#[tokio::test]
async fn the_questions_of_one_round_get_their_answers_at_the_same_time() {
    let fake = FakeServer::new().with_tools([tool("a")]);
    let questions = json!({
        "first": sampling_question(),
        "folders": {"method": "roots/list"},
        "second": sampling_question(),
    });
    fake.next("tools/call", Ok(asks(questions)));
    let sampling = Sampling::new(FakeModel::text("yes").client());
    let sampling = sampling.approve_with(Both(Barrier::new(2)));
    let server = fake.builder().sampling(sampling).build().unwrap();
    call(&server, "a").await.unwrap();
    let sent = fake.last("tools/call");
    let answers = sent["inputResponses"].as_object().unwrap();
    let keys: Vec<_> = answers.keys().collect();
    assert_eq!(keys, ["first", "folders", "second"]);
    assert_eq!(answers["folders"], json!({"roots": []}));
}

// ---- Tasks ----

/// The client did not offer tasks, so nobody would wait for this one. An empty result would hide that.
#[tokio::test]
async fn a_task_that_nobody_offered_is_an_error() {
    let task = json!({
        "resultType": "task", "taskId": "task-1", "status": "working",
        "createdAt": "2026-01-01T00:00:00Z", "lastUpdatedAt": "2026-01-01T00:00:00Z",
    });
    let mut no_id = task.clone();
    no_id.as_object_mut().unwrap().remove("taskId");
    for (options, answer) in [(None, task), (Some(TaskOptions::default()), no_id)] {
        let fake = FakeServer::new().with_tools([tool("a")]);
        let fake = fake.on("tools/call", move |_| Ok(answer.clone()));
        let server = fake.builder().tasks(options).build().unwrap();
        let error = call(&server, "a").await.unwrap_err();
        assert!(error.message().contains("task"), "{error}");
        assert_eq!(fake.count("tasks/get"), 0);
    }
}

/// A server with protocol 2025-11-25 refuses a tool that runs only as a task with the code for an unknown method.
#[tokio::test]
async fn an_old_tool_that_needs_a_task_says_so() {
    let refused = || Err(McpError::rpc(-32601, "Tool requires task augmentation"));
    for (fake, is_clear) in [(FakeServer::legacy(), true), (FakeServer::new(), false)] {
        let fake = fake.with_tools([tool("a")]);
        let server = fake.on("tools/call", move |_| refused()).server();
        let error = call(&server, "a").await.unwrap_err();
        let message = error.message();
        assert!(
            message.contains("Tool requires task augmentation"),
            "{message}"
        );
        assert_eq!(message.contains("2025-11-25"), is_clear, "{message}");
        assert!(cause(&error).is_unknown_method());
    }
}

// ---- Headers from arguments ----

fn with_header(header: Option<&str>) -> Value {
    let mut region = json!({"type": "string"});
    if let Some(header) = header {
        region["x-mcp-header"] = header.into();
    }
    tool_with(
        "a",
        json!({"type": "object", "properties": {"region": region}}),
    )
}

/// A server whose tool gets a new header after the first list. `pages`: how many pages the new list has before the tool.
async fn moved(pages: usize, fails_again: bool) -> HttpServer {
    let lists = AtomicUsize::new(0);
    HttpServer::start(move |request: &Request| {
        let result = match request.rpc() {
            "server/discover" => json!({
                "supportedVersions": ["2026-07-28"], "capabilities": {"tools": {}},
                "ttlMs": 0, "cacheScope": "private",
            }),
            "tools/list" => {
                let page = lists.fetch_add(1, Ordering::SeqCst);
                let mut list = match page {
                    0 => json!({"tools": [with_header(None)]}),
                    page if page <= pages => json!({"tools": [], "nextCursor": page.to_string()}),
                    _ => json!({"tools": [with_header(Some("Region"))], "nextCursor": "more"}),
                };
                // The first list stays fresh, so a list from the memory of the SDK would be the old one.
                list["ttlMs"] = 3_600_000.into();
                list["cacheScope"] = "private".into();
                list
            }
            "tools/call" if fails_again || request.header("mcp-param-region").is_none() => {
                let mut refused = request.error(-32020, "Header mismatch");
                refused.status = 400;
                return refused;
            }
            _ => text_result("ok"),
        };
        let mut result = result;
        result["resultType"] = "complete".into();
        request.result(result)
    })
    .await
}

async fn call_with_region(http: &HttpServer) -> Result<Vec<Content>> {
    let server = McpServer::http("test", http.url()).build().unwrap();
    let given = crate::support::object(json!({"region": "eu"}));
    let values = Values::new();
    let result = in_time(server.call_tool("a", given, &values)).await;
    server.close().await;
    result
}

#[tokio::test]
async fn a_tool_with_a_new_header_is_called_again_with_the_new_list() {
    for pages in [0, 2] {
        let http = moved(pages, false).await;
        assert_eq!(text(&call_with_region(&http).await.unwrap()), "ok");
        let calls = http.calls("tools/call");
        let headers: Vec<_> = calls
            .iter()
            .map(|call| call.header("mcp-param-region"))
            .collect();
        assert_eq!(headers, [None, Some("eu")]);
        // It stops at the page with the tool.
        assert_eq!(http.calls("tools/list").len(), pages + 2);
    }
}

#[tokio::test]
async fn a_second_refusal_of_the_headers_is_the_end() {
    let http = moved(0, true).await;
    let error = call_with_region(&http).await.unwrap_err();
    assert!(
        matches!(cause(&error), McpError::Rpc { code: -32020, .. }),
        "{error}"
    );
    assert_eq!(http.calls("tools/call").len(), 2);
}

/// A list without an end cannot hold the call for ever.
#[tokio::test]
async fn the_new_list_has_a_limit_of_pages() {
    let http = moved(usize::MAX, false).await;
    let error = call_with_region(&http).await.unwrap_err();
    assert!(
        matches!(cause(&error), McpError::Rpc { code: -32020, .. }),
        "{error}"
    );
    assert_eq!(http.calls("tools/list").len(), 101);
}

/// The old protocol has no such headers, so the code can mean something else there.
#[tokio::test]
async fn the_old_protocol_sends_no_second_call() {
    let http = HttpServer::start(|request: &Request| -> Response {
        legacy_start(request).unwrap_or_else(|| match request.rpc() {
            "tools/list" => request.result(json!({"tools": [with_header(None)]})),
            _ => request.error(-32020, "something else"),
        })
    })
    .await;
    call_with_region(&http).await.unwrap_err();
    assert_eq!(http.calls("tools/call").len(), 1);
}

// ---- Results with a schema ----

fn with_output(schema: Value) -> Value {
    let mut tool = tool("a");
    tool["outputSchema"] = schema;
    tool
}

/// Calls a tool with this schema that gives this result.
async fn result_of(schema: Value, result: Value) -> Result<Vec<Content>> {
    let fake = FakeServer::new().with_tools([with_output(schema)]);
    let server = fake.on("tools/call", move |_| Ok(result.clone())).server();
    call(&server, "a").await
}

fn structured(value: Value) -> Value {
    json!({"content": [{"type": "text", "text": "text"}], "structuredContent": value})
}

fn person() -> Value {
    json!({
        "type": "object",
        "properties": {"age": {"$ref": "#/$defs/age"}},
        "required": ["age"],
        "$defs": {"age": {"type": "integer"}},
    })
}

#[tokio::test]
async fn a_result_must_match_the_schema_of_its_tool() {
    result_of(person(), structured(json!({"age": 3})))
        .await
        .unwrap();

    let secret = "a private value";
    let error = result_of(person(), structured(json!({"age": secret}))).await;
    let error = error.unwrap_err();
    let expected = "Failed to call tool 'a': Invalid structured content returned by tool a at $.age (failed 'type').";
    assert_eq!(error.message(), expected);
    assert!(!format!("{error:?}").contains(secret));

    let error = result_of(person(), text_result("3")).await.unwrap_err();
    let expected = "Failed to call tool 'a': Tool a has an output schema but did not return structured content.";
    assert_eq!(error.message(), expected);
}

#[tokio::test]
async fn a_failure_of_a_tool_needs_no_structured_result() {
    let mut result = text_result("The person is not there.");
    result["isError"] = true.into();
    let error = result_of(person(), result).await.unwrap_err();
    assert_eq!(error.message(), "The person is not there.");
}

/// `null` is a result, and no result is none, also over the SDK.
#[tokio::test]
async fn a_schema_that_allows_null_needs_the_null() {
    let schema = json!({"type": ["string", "null"]});
    result_of(schema.clone(), structured(Value::Null))
        .await
        .unwrap();
    let error = result_of(schema.clone(), text_result("x")).await;
    assert!(error.unwrap_err().message().contains("did not return"));

    let http =
        crate::support::http::speak(false, json!({"tools": {}}), move |request| {
            match request.rpc() {
                "tools/list" => json!({"tools": [with_output(schema.clone())]}),
                _ => structured(Value::Null),
            }
        })
        .await;
    let server = McpServer::http("test", http.url()).build().unwrap();
    call(&server, "a").await.unwrap();
    server.close().await;
}

/// A list tells of a new schema. The result is for the new one, also when a run still has the old tool.
#[tokio::test]
async fn the_newest_schema_counts() {
    let fake = FakeServer::new().with_tools([with_output(person())]);
    let fake = fake.on("tools/call", |_| Ok(structured(json!({"age": "three"}))));
    let server = fake.server();
    let tools = server.tools(&Values::new(), None).await.unwrap();
    crate::support::run(&tools[0], json!({})).await.unwrap_err();
    fake.set_tools([with_output(json!({"type": "object"}))]);
    server.reload(&Values::new()).await.unwrap();
    crate::support::run(&tools[0], json!({})).await.unwrap();
}

/// A schema of a stranger must not open an address or a file, and it must not be ignored either.
#[tokio::test]
async fn a_schema_opens_no_address_and_a_wrong_one_is_an_error() {
    let http = HttpServer::start(|_| Response::json(json!({}))).await;
    let file = format!("file://{}/Cargo.toml", env!("CARGO_MANIFEST_DIR"));
    let wrong = [
        json!({"$ref": http.url()}),
        json!({"$schema": http.url()}),
        json!({"$ref": file}),
        json!({"type": 5}),
        json!({"pattern": "("}),
    ];
    for schema in wrong {
        let error = result_of(schema.clone(), structured(json!("a"))).await;
        let error = error.expect_err(&schema.to_string());
        assert!(
            error.message().contains("Invalid schema for tool a"),
            "{error}"
        );
    }
    assert!(http.seen().is_empty());
}

fn link(index: usize) -> Value {
    json!({"$ref": format!("#/$defs/{index}")})
}

/// A schema for a text, with so many references one after the other.
fn chain(length: usize, next: &dyn Fn(usize) -> Value) -> Value {
    let mut parts: JsonMap = (0..length)
        .map(|index| (index.to_string(), next(index + 1)))
        .collect();
    parts.insert(length.to_string(), json!({"type": "string"}));
    json!({"$ref": "#/$defs/0", "$defs": parts})
}

/// A check that could need more stack than there is does not start. The result still counts, and the log says it.
#[tokio::test]
async fn a_schema_that_is_too_large_is_left_out() {
    let (recorder, _guard) = crate::support::record::Recorder::start();
    result_of(chain(900, &link), structured(json!(5)))
        .await
        .unwrap_err();
    // Each level of the value can go through the whole chain.
    let deep = json!([[[[[[[[[[[[5]]]]]]]]]]]]);
    result_of(chain(900, &link), structured(json!([5])))
        .await
        .unwrap_err();
    assert!(recorder.warnings().is_empty());
    for (schema, value) in [(chain(1100, &link), json!(5)), (chain(900, &link), deep)] {
        result_of(schema, structured(value)).await.unwrap();
    }
    let log = recorder.warnings();
    let left_out = log.iter().filter(|line| line.contains("too complex"));
    assert_eq!(left_out.count(), 2, "{log:?}");
}

/// These schemas are small and would take the time or the stack of a simple check.
#[tokio::test(flavor = "multi_thread")]
async fn a_schema_that_wants_to_use_all_time_or_memory_does_not() {
    let round = json!({"$ref": "#/$defs/a", "$defs": {"a": {"allOf": [{"$ref": "#"}, {"$ref": "#/$defs/a"}]}}});
    let mut list = json!("x");
    let mut nested = json!({"type": "string"});
    for _ in 0..100 {
        list = json!([list]);
        nested = json!({"items": nested});
    }
    let mut deep = chain(900, &link);
    deep["$defs"]["900"] = json!({"items": {"$ref": "#/$defs/0"}});
    let cases = [
        (
            chain(200, &|index| json!({"allOf": [link(index), link(index)]})),
            json!("a"),
        ),
        (chain(900, &link), json!("a")),
        (chain(20_000, &link), json!("a")),
        (round, json!("a")),
        (nested, list.clone()),
        // The largest chain that is still checked, once on each level.
        (deep.clone(), json!([[[[[[[[["x"]]]]]]]]])),
        (deep, list),
        (
            json!({"pattern": "^(?=a)(a+)+$"}),
            json!(format!("{}b", "a".repeat(60))),
        ),
    ];
    for (index, (schema, value)) in cases.into_iter().enumerate() {
        let started = std::time::Instant::now();
        let _ = result_of(schema, structured(value)).await;
        assert!(started.elapsed() < Duration::from_secs(5), "case {index}");
    }
}
