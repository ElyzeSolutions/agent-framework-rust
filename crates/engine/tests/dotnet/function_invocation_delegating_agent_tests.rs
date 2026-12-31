//! Function middleware in a whole run.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Content, JsonMap};
use agent_framework_core::{
    Delivery, Middleware, MiddlewareSet, Tool, ToolCall, ToolContext, from_fn,
};
use agent_framework_testkit::{
    FakeClient, Play, Reply, answer, contents, failing_tool, in_time, options, results, say, tool,
};
use serde_json::json;
use tokio::sync::{Barrier, Notify};

type Names = Arc<Mutex<Vec<String>>>;

fn call(call_id: &str, name: &str) -> Content {
    Content::function_call(call_id, name, JsonMap::new())
}

fn lines(names: &Names) -> Vec<String> {
    names.lock().unwrap().clone()
}

/// The model calls one tool and answers then.
fn one_call(name: &str) -> FakeClient {
    FakeClient::new([answer(vec![call("call_123", name)]), say("done")])
}

/// Remembers the name of each tool that it sees.
fn sees(names: &Names) -> MiddlewareSet {
    let names = Arc::clone(names);
    let look = from_fn(move |call: &mut ToolCall, next| {
        let name = call.tool().name().to_owned();
        names.lock().unwrap().push(name);
        Box::pin(async move { next.run(call).await })
    });
    MiddlewareSet::new().with_tool(look)
}

/// Gives a text in the place of `TestFunction`.
fn answers(text: &'static str) -> impl Middleware<ToolCall> {
    from_fn(move |call: &mut ToolCall, next| {
        Box::pin(async move {
            if call.tool().name() != "TestFunction" {
                return next.run(call).await;
            }
            call.output = Some(vec![Content::text(text)]);
            Ok(())
        })
    })
}

/// Two runs share one client and one set of options, and add the same tool at the same time.
#[tokio::test]
async fn run_async_shared_client_and_options_isolates_function_middleware_async() {
    for is_streamed in [false, true] {
        let function = tool("TestFunction", &[], |_| "Function result".to_owned());
        let both = Arc::new(Barrier::new(2));
        let schema = json!({"type": "object"});
        let (added, gate) = (function.clone(), Arc::clone(&both));
        let load = move |_: JsonMap, context: ToolContext| {
            let (added, gate) = (added.clone(), Arc::clone(&gate));
            async move {
                gate.wait().await;
                context.tools.add(&[added]).unwrap();
                "Function added"
            }
        };
        let loader = Tool::with_schema("LoadFunction", "", schema, load);
        let model = || {
            Reply::decide(|request| {
                let results = results(request.messages.visible());
                match results.last() {
                    None => answer(vec![call("load", "LoadFunction")]),
                    Some(("load", _)) => answer(vec![call("invoke", "TestFunction")]),
                    Some(_) => say("Complete"),
                }
            })
        };
        let client = FakeClient::new((0..12).map(|_| model()));
        let shared = options(&[loader]);
        let run = |middleware: MiddlewareSet| {
            let play = Play::new(&client, shared.clone()).middleware(middleware);
            play.run(is_streamed)
        };
        let (first, second) = (Names::default(), Names::default());
        let sets = (
            sees(&first).with_tool(answers("First")),
            sees(&second).with_tool(answers("Second")),
        );
        let ends = tokio::join!(run(sets.0), run(sets.1));
        let plain = tokio::join!(run(MiddlewareSet::new()), run(MiddlewareSet::new()));
        for (played, expected) in [
            (ends.0, "First"),
            (ends.1, "Second"),
            (plain.0, "Function result"),
            (plain.1, "Function result"),
        ] {
            let results = results(&played.response().messages);
            assert_eq!(results, [("load", "Function added"), ("invoke", expected)]);
        }
        let expected = ["LoadFunction", "TestFunction"];
        assert_eq!(lines(&first), expected);
        assert_eq!(lines(&second), expected);
        assert_eq!((shared.tools.len(), function.call_count()), (1, 2));
    }
}

/// A tool runs another run. Each middleware sees only the calls of its own run.
#[tokio::test]
async fn run_async_nested_agent_isolates_function_middleware_async() {
    for (is_streamed, is_nested_streamed) in
        [(false, false), (false, true), (true, false), (true, true)]
    {
        let (inner, outer) = (Names::default(), Names::default());
        let inner_names = Arc::clone(&inner);
        let schema = json!({"type": "object"});
        let nested = move |_: JsonMap, _: ToolContext| {
            let function = tool("InnerFunction", &[], |_| "Inner result".to_owned());
            let client = FakeClient::new([
                answer(vec![call("inner", "InnerFunction")]),
                say("Inner complete"),
            ]);
            let play = Play::new(&client, options(&[function]));
            let play = play.middleware(sees(&inner_names));
            async move {
                let played = play.run(is_nested_streamed).await;
                played.response().messages.last().unwrap().text()
            }
        };
        let function = Tool::with_schema("OuterFunction", "", schema, nested);
        let client = one_call("OuterFunction");
        let play = Play::new(&client, options(&[function])).middleware(sees(&outer));
        let played = play.run(is_streamed).await;
        assert_eq!(lines(&inner), ["InnerFunction"]);
        assert_eq!(lines(&outer), ["OuterFunction"]);
        let results = results(&played.response().messages);
        assert_eq!(results, [("call_123", "Inner complete")]);
    }
}

#[tokio::test]
async fn run_async_function_throws_exception_middleware_can_handle_async() {
    let handles = from_fn(|call: &mut ToolCall, next| {
        Box::pin(async move {
            assert!(next.run(call).await.is_err());
            call.output = Some(vec![Content::text("Error handled by middleware")]);
            Ok(())
        })
    });
    let client = one_call("TestFunction");
    let function = failing_tool("TestFunction", "Function error");
    let play = Play::new(&client, options(&[function]));
    let play = play.middleware(MiddlewareSet::new().with_tool(handles));
    let answer = play.whole().await.unwrap();
    let expected = [("call_123", "Error handled by middleware")];
    assert_eq!(results(&answer.response.messages), expected);
    let requests = client.requests();
    assert_eq!(results(requests[1].messages.visible()), expected);
    let contents = contents(requests[1].messages.visible());
    let mut all = contents.iter().filter_map(|part| part.as_function_result());
    assert!(all.all(|result| result.exception.is_none()));
}

#[tokio::test]
async fn run_async_middleware_modifies_result_modified_result_used_async() {
    let changes = from_fn(|call: &mut ToolCall, next| {
        Box::pin(async move {
            next.run(call).await?;
            call.output = Some(vec![Content::text("Modified by middleware")]);
            Ok(())
        })
    });
    let client = one_call("TestFunction");
    let function = tool("TestFunction", &[], |_| "Original result".to_owned());
    let play = Play::new(&client, options(std::slice::from_ref(&function)));
    let play = play.middleware(MiddlewareSet::new().with_tool(changes));
    let answer = play.whole().await.unwrap();
    let expected = [("call_123", "Modified by middleware")];
    assert_eq!(results(&answer.response.messages), expected);
    assert_eq!(results(client.requests()[1].messages.visible()), expected);
    assert_eq!(function.call_count(), 1);
}

/// Without the other tool of the .NET test: here a middleware cannot put another tool in the place of the called one.
#[tokio::test]
async fn run_async_repeated_continuation_after_replacement_invokes_later_middleware_again_async() {
    let order = Names::default();
    let log = Arc::clone(&order);
    let first = from_fn(move |call: &mut ToolCall, next| {
        let log = Arc::clone(&log);
        Box::pin(async move {
            log.lock().unwrap().push("First-Pre".to_owned());
            next.run(call).await?;
            log.lock().unwrap().push("First-Between".to_owned());
            next.run(call).await
        })
    });
    let log = Arc::clone(&order);
    let function = tool("TestFunction", &[], move |_| {
        log.lock().unwrap().push("Executed".to_owned());
        "Original result".to_owned()
    });
    let set = MiddlewareSet::new().with_tool(first);
    let play = Play::new(&one_call("TestFunction"), options(&[function])).middleware(set);
    let answer = play.middleware(sees(&order)).whole().await.unwrap();
    let expected = [
        "First-Pre",
        "TestFunction",
        "Executed",
        "First-Between",
        "TestFunction",
        "Executed",
    ];
    assert_eq!(lines(&order), expected);
    let results = results(&answer.response.messages);
    assert_eq!(results, [("call_123", "Original result")]);
}

/// Rust has no token as an argument. A dropped run drops the work of a middleware that waits.
#[tokio::test]
async fn run_async_cancellation_token_propagated_to_middleware_async() {
    let (started, held) = (Arc::new(Notify::new()), Arc::new(()));
    let (signal, holds) = (Arc::clone(&started), Arc::clone(&held));
    let waits = from_fn(move |_: &mut ToolCall, _| {
        let (signal, held) = (Arc::clone(&signal), Arc::clone(&holds));
        Box::pin(async move {
            signal.notify_one();
            std::future::pending::<()>().await;
            drop(held);
            Ok(())
        })
    });
    let function = tool("TestFunction", &[], |_| "never".to_owned());
    let play = Play::new(
        &one_call("TestFunction"),
        options(std::slice::from_ref(&function)),
    );
    let play = play.middleware(MiddlewareSet::new().with_tool(waits));
    let run = tokio::spawn(play.open(Delivery::Whole).unwrap().finish());
    in_time(started.notified()).await;
    run.abort();
    assert!(in_time(run).await.unwrap_err().is_cancelled());
    let is_free = async {
        while Arc::strong_count(&held) > 1 {
            tokio::task::yield_now().await;
        }
    };
    in_time(is_free).await;
    assert_eq!(function.call_count(), 0);
}
