//! Limits that the Python version does not have: an exact number of tool calls, tools that do not count, and tools that run alone.

use std::num::NonZero;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agent_framework_core::types::JsonMap;
use agent_framework_core::{
    CallPurpose, ChatContext, FinalReason, MiddlewareSet, Tool, ToolContext, ToolMode, from_fn,
};
use agent_framework_engine::RunEnd;
use agent_framework_testkit::{
    BROKE_OUT, FakeClient, ManualClock, Play, answer, contents, options, results, say, tool,
};
use serde_json::json;

use super::{call, gives};

#[tokio::test]
async fn an_exact_limit_gives_places_in_the_order_of_the_model() {
    let work = gives("work", "ok");
    let calls = ["1", "2", "3"].map(|id| call(id, "work"));
    let client = FakeClient::new([answer(calls.to_vec())]).with_final(say("done"));
    let play = Play::new(&client, options(std::slice::from_ref(&work))).config(|config| {
        config.limits.tool_calls = NonZero::new(2);
        config.limits.is_exact = true;
    });
    let answer = play.whole().await.unwrap();
    assert_eq!(answer.end, RunEnd::Limited(FinalReason::ToolCalls));
    assert_eq!(work.call_count(), 2);
    let results = results(&answer.response.messages);
    assert_eq!(results[..2], [("1", "ok"), ("2", "ok")]);
    assert!(results[2].1.contains("did not run"), "{}", results[2].1);
    let refused = contents(&answer.response.messages)[5].clone();
    let refused = refused.as_function_result().unwrap();
    assert_eq!(refused.exception, None, "nothing failed");
    assert_eq!(client.calls(), 2);
}

/// A transport starts no request after the deadline. The answer that ends the run must still come.
#[tokio::test]
async fn the_last_call_after_the_time_limit_has_no_deadline() {
    let clock = ManualClock::new();
    let work = tool("work", &[], {
        let clock = clock.clone();
        move |_| {
            clock.advance(Duration::from_secs(10));
            "ok".to_owned()
        }
    });
    let client = FakeClient::new([answer(vec![call("1", "work")])]).with_final(say("done"));
    let play = Play::new(&client, options(std::slice::from_ref(&work))).config(|config| {
        config.limits.time = Some(Duration::from_secs(5));
        config.clock = Arc::new(clock);
    });
    let answer = play.whole().await.unwrap();
    assert_eq!(answer.end, RunEnd::Limited(FinalReason::Time));
    let requests = client.requests();
    let deadlines = requests
        .iter()
        .map(|request| request.call.deadline.is_some());
    assert_eq!(deadlines.collect::<Vec<_>>(), [true, false]);
}

/// The time can also pass while middleware works. The transport would refuse this request, and the run would have no answer.
#[tokio::test]
async fn a_call_whose_time_passes_in_middleware_is_the_last_one() {
    for is_streamed in [false, true] {
        let clock = ManualClock::new();
        let slow = {
            let clock = clock.clone();
            from_fn(move |context: &mut ChatContext, next| {
                clock.advance(Duration::from_secs(10));
                Box::pin(async move { next.run(context).await })
            })
        };
        let work = gives("work", "ok");
        // The service can ignore that the tools are off.
        let client = FakeClient::new([answer(vec![call("1", "work")])]);
        let middleware = MiddlewareSet::new().with_chat(slow);
        let play = Play::new(&client, options(std::slice::from_ref(&work))).config(|config| {
            config.limits.time = Some(Duration::from_secs(5));
            config.clock = Arc::new(clock);
        });
        let played = play.middleware(middleware).run(is_streamed).await;
        let request = &client.requests()[0];
        assert_eq!(request.call.deadline, None);
        assert_eq!(request.call.purpose, CallPurpose::Final(FinalReason::Time));
        let choice = request.options.tool_choice.as_ref().unwrap();
        assert_eq!(choice.mode(), ToolMode::None);
        assert_eq!((client.calls(), work.call_count()), (1, 0));
        assert_eq!(played.response().text(), BROKE_OUT);
    }
}

#[tokio::test]
async fn an_uncounted_tool_needs_no_place() {
    let (free, work) = (gives("free", "ok").uncounted(), gives("work", "ok"));
    let calls = vec![call("1", "free"), call("2", "work"), call("3", "free")];
    let client = FakeClient::new([answer(calls)]).with_final(say("done"));
    let play = Play::new(&client, options(&[free.clone(), work.clone()])).config(|config| {
        config.limits.tool_calls = NonZero::new(1);
        config.limits.is_exact = true;
    });
    play.whole().await.unwrap();
    assert_eq!((free.call_count(), work.call_count()), (2, 1));
}

#[tokio::test]
async fn an_exclusive_tool_runs_alone() {
    let running = Arc::new(AtomicUsize::new(0));
    let most_beside_write = Arc::new(AtomicUsize::new(0));
    let make = |name: &str| {
        let is_write = name == "write";
        let (running, most) = (Arc::clone(&running), Arc::clone(&most_beside_write));
        let schema = json!({"type": "object"});
        Tool::with_schema(name, "", schema, move |_: JsonMap, _| {
            let (running, most) = (Arc::clone(&running), Arc::clone(&most));
            async move {
                running.fetch_add(1, Ordering::SeqCst);
                for _ in 0..5 {
                    tokio::task::yield_now().await;
                    if is_write {
                        most.fetch_max(running.load(Ordering::SeqCst), Ordering::SeqCst);
                    }
                }
                running.fetch_sub(1, Ordering::SeqCst);
                "ok"
            }
        })
    };
    let names = ["read", "read", "write", "read", "write"];
    let calls = names.iter().enumerate();
    let calls = calls.map(|(number, name)| call(&number.to_string(), name));
    let client = FakeClient::new([answer(calls.collect()), say("done")]);
    let play = Play::new(&client, options(&[make("read"), make("write").exclusive()]));
    let response = play.whole().await.unwrap().response;
    let expected = ["0", "1", "2", "3", "4"].map(|id| (id, "ok"));
    assert_eq!(results(&response.messages), expected);
    assert_eq!(most_beside_write.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_tool_can_ask_for_the_answer() {
    let schema = json!({"type": "object"});
    let enough = Tool::with_schema(
        "enough",
        "",
        schema,
        async |_: JsonMap, context: ToolContext| {
            context.control.answer_now();
            "I have all"
        },
    );
    let client = FakeClient::new([answer(vec![call("1", "enough")])]).with_final(say("answer"));
    let play = Play::new(&client, options(&[enough]));
    let play = play.config(|config| config.limits.model_calls = 10);
    let answer = play.whole().await.unwrap();
    assert_eq!(answer.end, RunEnd::Limited(FinalReason::Requested));
    assert_eq!(answer.response.messages.last().unwrap().text(), "answer");
    let last = &client.requests()[1];
    assert_eq!(
        last.call.purpose,
        CallPurpose::Final(FinalReason::Requested)
    );
    assert_eq!(
        last.options.tool_choice.as_ref().unwrap().mode(),
        ToolMode::None
    );
    assert_eq!(last.options.tools.len(), 1, "the tools stay in the request");
}
