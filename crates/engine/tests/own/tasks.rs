//! Each tool works in a task of its own.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap};
use agent_framework_core::{
    Delivery, MiddlewareSet, Tool, ToolCall, ToolContext, ToolError, from_fn,
};
use agent_framework_testkit::{
    FakeClient, Play, answer, contents, in_time, options, partial, results, say, tool,
};
use futures_util::{FutureExt as _, StreamExt as _};
use serde_json::json;
use tokio::sync::Notify;

use super::{call, endless, gives};

#[tokio::test]
async fn a_tool_goes_on_when_nobody_reads() {
    let (go, is_done) = (Arc::new(Notify::new()), Arc::new(AtomicBool::new(false)));
    let (gate, done) = (Arc::clone(&go), Arc::clone(&is_done));
    let schema = json!({"type": "object"});
    let slow = Tool::with_schema("slow", "", schema, move |_: JsonMap, _| {
        let (gate, done) = (Arc::clone(&gate), Arc::clone(&done));
        async move {
            gate.notified().await;
            tokio::task::yield_now().await;
            done.store(true, Ordering::SeqCst);
            "ok"
        }
    });
    let client = FakeClient::new([answer(vec![call("1", "slow")]), say("done")]);
    let play = Play::new(&client, options(std::slice::from_ref(&slow)));
    let mut stream = play.open(Delivery::Streamed).unwrap();
    stream.next().await.unwrap().unwrap();
    // One look starts the tool. After it, nobody reads until the tool is done.
    assert!(stream.next().now_or_never().is_none());
    go.notify_one();
    let ends = async {
        while !is_done.load(Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
    };
    in_time(ends).await;
    let response = in_time(stream.finish()).await.unwrap().response;
    assert_eq!(results(&response.messages), [("1", "ok")]);
    assert_eq!(slow.call_count(), 1);
}

#[tokio::test]
async fn a_tool_that_panics_is_a_tool_that_failed() {
    let broken = tool("broken", &[], |_| panic!("no such row"));
    let calls = vec![call("1", "broken"), call("2", "good")];
    let client = FakeClient::new([answer(calls), say("done")]);
    let play = Play::new(&client, options(&[broken, gives("good", "ok")]));
    let response = play.whole().await.unwrap().response;
    assert_eq!(response.messages.last().unwrap().text(), "done");
    let expected = [("1", "Error: Function failed."), ("2", "ok")];
    assert_eq!(results(&response.messages), expected);
    let all = contents(&response.messages);
    let mut exceptions = all
        .iter()
        .filter_map(|content| content.as_function_result()?.exception.as_deref());
    assert!(exceptions.next().unwrap().contains("no such row"));
}

/// Each middleware sees the panic of a tool as an error. Nobody can check the text of a middleware that panics, so it stays away.
#[tokio::test]
async fn middleware_sees_a_panic_and_its_own_one_has_no_text() {
    for is_of_tool in [true, false] {
        let broken = tool("broken", &[], move |_| {
            assert!(!is_of_tool, "SECRET");
            "ok".to_owned()
        });
        let guard = from_fn(move |call: &mut ToolCall, next| {
            Box::pin(async move {
                let end = next.run(call).await;
                assert!(end.is_err(), "SECRET");
                Err(ToolError::message("checked"))
            })
        });
        let client = FakeClient::new([answer(vec![call("1", "broken")]), say("done")]);
        let play = Play::new(&client, options(&[broken]));
        let play =
            play.request(|request| request.middleware = MiddlewareSet::new().with_tool(guard));
        let response = play.whole().await.unwrap().response;
        let all = contents(&response.messages);
        let mut exceptions = all
            .iter()
            .filter_map(|content| content.as_function_result()?.exception.as_deref());
        let expected = if is_of_tool {
            "checked"
        } else {
            "A middleware of the tool panicked."
        };
        assert_eq!(exceptions.next(), Some(expected));
        assert!(!format!("{all:?}").contains("SECRET"));
    }
}

/// The effect of a tool that was stopped while it worked is not known, whoever stopped it.
#[tokio::test]
async fn an_abort_says_which_neighbor_had_started() {
    let (work, started) = endless("work");
    let guard = from_fn(move |call: &mut ToolCall, next| {
        let started = Arc::clone(&started);
        Box::pin(async move {
            if call.tool().name() != "forbidden" {
                return next.run(call).await;
            }
            started.notified().await;
            Err(ToolError::Abort(Error::new(
                ErrorKind::Middleware,
                "not allowed",
            )))
        })
    });
    let calls = vec![call("1", "work"), call("2", "forbidden")];
    let client = FakeClient::new([answer(calls)]);
    let play = Play::new(&client, options(&[work, gives("forbidden", "never")]));
    let play = play.middleware(MiddlewareSet::new().with_tool(guard));
    let error = play.whole().await.unwrap_err();
    assert!(error.to_string().contains("not allowed"));
    let made = partial(&error);
    let results = results(&made.messages);
    assert!(results[0].1.contains("not known whether"), "{results:?}");
    assert!(
        results[1].1.contains("aborted by middleware"),
        "{results:?}"
    );
}

#[tokio::test]
async fn a_finished_neighbor_keeps_its_result_when_the_run_stops() {
    let log: Arc<Mutex<Vec<String>>> = Arc::default();
    let (work, started) = endless("work");
    let seen = Arc::clone(&log);
    let good = tool("good", &[], move |_| {
        seen.lock().unwrap().push("good".to_owned());
        "ok".to_owned()
    });
    let client = FakeClient::new([answer(vec![call("1", "good"), call("2", "work")])]);
    let stop = agent_framework_core::StopToken::new();
    let token = stop.clone();
    let play = Play::new(&client, options(&[good.clone(), work]));
    let play = play.request(|request| request.stop = token);
    let (end, ()) = tokio::join!(play.whole(), async {
        started.notified().await;
        while log.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
        stop.stop("enough");
    });
    let made = partial(&end.unwrap_err());
    assert_eq!(results(&made.messages)[0], ("1", "ok"));
    assert_eq!(good.call_count(), 1);
    let count = made.messages.iter().flat_map(|message| &message.contents);
    let calls = count.filter(|content| Content::as_function_call(content).is_some());
    assert_eq!(calls.count(), 2, "each call and each result is there");
}

/// Each call has its own marks, also when two calls of one tool run at the same time. A failed call leaves none.
#[tokio::test]
async fn a_tool_can_mark_its_result_for_the_program() {
    let schema = json!({"type": "object"});
    let load = Tool::with_schema(
        "load",
        "",
        schema,
        |arguments: JsonMap, context: ToolContext| {
            let name = arguments["name"].as_str().unwrap().to_owned();
            context.result_properties.set("loaded", name.as_str());
            std::future::ready(if name == "broken" {
                Err(Error::new(ErrorKind::Tool, "broken"))
            } else {
                Ok(name)
            })
        },
    );
    let calls = ["one", "two", "broken"]
        .map(|name| Content::function_call(name, "load", json!({"name": name}).to_string()));
    let client = FakeClient::new([answer(calls.to_vec()), say("done")]);
    let play = Play::new(&client, options(std::slice::from_ref(&load)));
    let response = play.whole().await.unwrap().response;
    let contents = contents(&response.messages).into_iter();
    let marks: Vec<_> = contents
        .filter(|content| content.as_function_result().is_some())
        .map(|content| content.additional_properties.get("loaded"))
        .collect();
    assert_eq!(marks, [Some(&json!("one")), Some(&json!("two")), None]);
}
