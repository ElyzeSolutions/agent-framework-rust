//! Large and strange answers of a server.

use std::num::NonZeroUsize;
use std::sync::Arc;

use agent_framework_core::types::{Content, JsonMap};
use agent_framework_core::{Tool, ToolContext, Values};
use agent_framework_mcp::{HOST_PAYLOAD, McpError, McpServer, ResultContent};
use serde_json::{Value, json};

use crate::support::fake::{FakeServer, text_result, tool, tool_with};
use crate::support::http::{HttpServer, Response, speak};
use crate::support::{object, run_with, text};

fn answers(result: Value) -> FakeServer {
    let fake = FakeServer::new().with_tools([tool("a")]);
    fake.on("tools/call", move |_| Ok(result.clone()))
}

async fn first_tool(server: &McpServer) -> Tool {
    let mut tools = server.tools(&Values::new(), None).await.unwrap();
    tools.remove(0)
}

async fn call(server: &McpServer) -> Vec<Content> {
    let result = server.call_tool("a", JsonMap::new(), &Values::new()).await;
    result.unwrap()
}

#[tokio::test]
async fn an_answer_larger_than_the_limit_is_a_typed_error_and_the_server_stays_usable() {
    for is_legacy in [false, true] {
        let remote = speak(is_legacy, json!({"tools": {}}), |request| {
            if request.rpc() == "tools/list" {
                let schema = json!({"type": "object", "properties": {"size": {}}});
                return json!({"tools": [tool_with("a", schema)], "ttlMs": 0, "cacheScope": "private"});
            }
            let size = request.body["params"]["arguments"]["size"].as_u64();
            let size = usize::try_from(size.unwrap_or(0)).unwrap();
            text_result(&"x".repeat(size))
        })
        .await;
        let builder = McpServer::http("server", remote.url());
        let limit = NonZeroUsize::new(4096).unwrap();
        let server = builder.max_response_bytes(limit).build().unwrap();
        let call = async |size: usize| {
            let arguments = object(json!({"size": size}));
            server.call_tool("a", arguments, &Values::new()).await
        };
        assert_eq!(text(&call(3000).await.unwrap()).len(), 3000);
        let error = call(5000).await.unwrap_err();
        assert_eq!(
            error.downcast_ref(),
            Some(&McpError::TooLarge { limit: 4096 }),
            "{error:?}"
        );
        assert_eq!(text(&call(10).await.unwrap()).len(), 10);
    }
}

#[tokio::test]
async fn a_long_text_is_cut_at_a_character_and_the_model_knows_it() {
    let result = json!({"content": [
        {"type": "text", "text": "äöü☃"},
        {"type": "image", "data": "AAAA", "mimeType": "image/png"},
        {"type": "text", "text": "☃☃☃"},
        {"type": "text", "text": "last"},
    ]});
    // The limit, the texts that stay, and how many characters are missing.
    let cases: [(usize, &[&str], usize); 4] = [
        (1, &["ä"], 10),
        (5, &["äöü☃", "☃"], 6),
        (7, &["äöü☃", "☃☃☃"], 4),
        (11, &["äöü☃", "☃☃☃", "last"], 0),
    ];
    for (limit, kept, missing) in cases {
        let builder = answers(result.clone()).builder();
        let server = builder.max_result_chars(NonZeroUsize::new(limit));
        let server = server.build().unwrap();
        let contents = call(&server).await;
        let mut texts: Vec<_> = contents.iter().filter_map(Content::as_text).collect();
        if missing > 0 {
            let note = texts.pop().unwrap();
            assert!(note.contains(&format!(" {missing} characters")), "{note}");
        }
        assert_eq!(texts, kept);
        assert_eq!(contents.len(), kept.len() + 1 + usize::from(missing > 0));
    }
}

#[tokio::test]
async fn the_text_of_a_failed_tool_has_the_same_limit() {
    let mut result = text_result(&"x".repeat(1000));
    result["isError"] = true.into();
    let builder = answers(result).builder();
    let server = builder.max_result_chars(NonZeroUsize::new(10));
    let server = server.build().unwrap();
    let error = server.call_tool("a", JsonMap::new(), &Values::new()).await;
    let error = error.unwrap_err();
    assert!(error.message().starts_with("xxxxxxxxxx\n["), "{error}");
    assert!(error.message().len() < 200);
}

#[tokio::test]
async fn the_program_chooses_between_text_and_structured_content() {
    let both = json!({
        "content": [{"type": "text", "text": "text"}],
        "structuredContent": {"key": "value"},
    });
    let only_text = text_result("text");
    let structured = r#"{"key":"value"}"#;
    let cases: [(ResultContent, &str, &str); 5] = [
        (ResultContent::StructuredFirst, structured, "text"),
        (ResultContent::ContentFirst, "text", "text"),
        (ResultContent::ContentOnly, "text", "text"),
        (ResultContent::StructuredOnly, structured, "null"),
        (ResultContent::Both, &format!("text\n{structured}"), "text"),
    ];
    for (mode, of_both, of_text) in cases {
        for (result, expected) in [(&both, of_both), (&only_text, of_text)] {
            let builder = answers(result.clone()).builder().result_content(mode);
            let server = builder.build().unwrap();
            let text = text(&call(&server).await).replace(' ', "");
            assert_eq!(text, expected, "{mode:?}");
        }
    }
}

#[tokio::test]
async fn the_program_can_make_the_text_of_a_prompt() {
    let fake = FakeServer::new().on("prompts/get", |_| {
        Ok(json!({"messages": [{"role": "user", "content": {"type": "text", "text": "hi"}}]}))
    });
    let builder = fake.builder().parse_prompt(|prompt| {
        let count = prompt["messages"].as_array().unwrap().len();
        Ok(format!("{count} message"))
    });
    let server = builder.build().unwrap();
    let text = server.get_prompt("p", JsonMap::new(), &Values::new()).await;
    assert_eq!(text.unwrap(), "1 message");
}

#[tokio::test]
async fn all_servers_of_a_run_share_the_limit_for_the_program() {
    let result = text_result(&"x".repeat(500));
    let size = result.to_string().len();
    let mut tools = Vec::new();
    for limit in [size, size * 2] {
        let builder = answers(result.clone()).builder();
        let server = builder.max_host_payload_bytes(limit).build().unwrap();
        tools.push(first_tool(&server).await);
    }
    let is_kept = async |tool: &Tool, run: &Arc<str>| {
        let context = ToolContext {
            run_id: Arc::clone(run),
            ..ToolContext::default()
        };
        let properties = context.result_properties.clone();
        run_with(tool, json!({}), context).await.unwrap();
        properties.take().contains_key(HOST_PAYLOAD)
    };
    let run: Arc<str> = "run".into();
    let [small, large] = &tools[..] else {
        panic!("two tools");
    };
    // The larger limit is the one of the run.
    assert!(is_kept(small, &run).await);
    assert!(!is_kept(small, &run).await);
    assert!(is_kept(large, &run).await);
    assert!(!is_kept(large, &run).await);
    // Ended runs leave nothing behind that a later run could meet.
    for number in 0..500 {
        let run: Arc<str> = format!("run-{number}").into();
        assert!(is_kept(small, &run).await, "{number}");
        assert!(!is_kept(small, &run).await, "{number}");
    }
    // A call without a run has only the limit of its own result.
    for _ in 0..3 {
        assert!(is_kept(small, &Arc::from("")).await);
    }
}

#[tokio::test]
async fn a_hostile_answer_is_an_error_and_not_the_end_of_the_program() {
    let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    let bodies = [
        String::new(),
        "null".to_owned(),
        "[]".to_owned(),
        "{\"jsonrpc\":\"2.0\"".to_owned(),
        "\u{0}\u{1}".to_owned(),
        deep.clone(),
        format!("{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"content\":{deep}}}}}"),
    ];
    for body in bodies {
        let answer = body.clone();
        let remote = HttpServer::start(move |request| {
            if request.rpc() == "tools/call" {
                let mut response = Response::json(Value::Null);
                response.body.clone_from(&answer);
                return response;
            }
            let start = crate::support::http::legacy_start(request);
            start.unwrap_or_else(|| request.result(json!({"tools": [tool("a")]})))
        })
        .await;
        let builder = McpServer::http("server", remote.url());
        let server = builder.request_timeout(std::time::Duration::from_secs(2));
        let server = server.build().unwrap();
        server.connect(&Values::new()).await.unwrap();
        let values = Values::new();
        let call = server.call_tool("a", JsonMap::new(), &values);
        let result = agent_framework_testkit::in_time(call).await;
        assert!(result.is_err(), "{body:.40}");
        // The next request still works.
        let tools = agent_framework_testkit::in_time(server.tools(&values, None));
        assert_eq!(tools.await.unwrap().len(), 1);
    }
}

#[tokio::test]
async fn a_long_error_and_a_long_prompt_have_the_limit_of_a_result() {
    let long = "x".repeat(1000);
    let error = McpError::rpc(-32000, long.clone());
    let fake = FakeServer::new().on("tools/call", {
        let error = error.clone();
        move |_| Err(error.clone())
    });
    let fake = fake.on("prompts/get", move |_| {
        let content = json!({"type": "text", "text": long});
        Ok(json!({"messages": [{"role": "user", "content": content}]}))
    });
    let builder = fake.builder().max_result_chars(NonZeroUsize::new(10));
    let server = builder.build().unwrap();
    let values = Values::new();
    let failure = server.call_tool("a", JsonMap::new(), &values).await;
    let failure = failure.unwrap_err();
    let prompt = server.get_prompt("p", JsonMap::new(), &values).await;
    for text in [failure.message(), &prompt.unwrap()] {
        assert!(text.starts_with("xxxxxxxxxx\n["), "{text}");
        assert!(text.contains(" 990 characters"), "{text}");
    }
    // The program still gets everything.
    assert_eq!(failure.downcast_ref(), Some(&error));
}

#[tokio::test]
async fn all_pages_of_a_list_together_have_the_limit_of_one_answer() {
    let page = |index: usize| vec![tool(&format!("tool-{index}-{}", "x".repeat(400)))];
    for (pages, is_good) in [(3, true), (30, false)] {
        let fake = FakeServer::new().with_pages("tools/list", (0..pages).map(page).collect());
        let limit = NonZeroUsize::new(4096).unwrap();
        let server = fake.builder().max_response_bytes(limit).build().unwrap();
        let tools = server.tools(&Values::new(), None).await;
        if is_good {
            assert_eq!(tools.unwrap().len(), pages);
        } else {
            let expected = McpError::TooLarge { limit: 4096 };
            assert_eq!(tools.unwrap_err().downcast_ref(), Some(&expected));
            assert!(fake.count("tools/list") < pages);
        }
    }
}
