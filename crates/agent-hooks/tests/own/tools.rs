//! Tool calls: several at once, a panic, and a call that waited for a person.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_agent::ChatAgent;
use agent_framework_agent_hooks::AgentHooks;
use agent_framework_agent_hooks::sdk::{AgentContext, Interceptor, Verdict};
use agent_framework_core::types::{Content, FunctionCall, JsonMap, Message, Role};
use agent_framework_core::{AgentExt, Session, Tool};
use agent_framework_testkit::{FakeClient, answer, contents, reloaded, results, say, tool};
use async_trait::async_trait;
use serde_json::{Value, json};

use crate::guards::{Allow, Records, deny};
use crate::runs::{Weather, asks, asks_weather, hooks, play};

/// Fails when a second event comes while it still thinks about the first one.
#[derive(Default)]
struct OneAtATime(AtomicBool);

#[async_trait]
impl Interceptor for OneAtATime {
    async fn intercept(&self, _: &AgentContext) -> Verdict {
        assert!(!self.0.swap(true, Ordering::SeqCst));
        for _ in 0..3 {
            tokio::task::yield_now().await;
        }
        self.0.store(false, Ordering::SeqCst);
        Verdict::allow()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tools_that_run_at_once_give_one_order_of_events() {
    let (guard, records) = (Allow::default(), Records::default());
    let schema = json!({"type": "object"});
    let slow = Tool::with_schema("slow", "", schema, |arguments: JsonMap, _| async move {
        tokio::task::yield_now().await;
        arguments["n"].to_string()
    });
    let ids: Vec<String> = (0..8).map(|n| format!("c{n}")).collect();
    let calls = ids.iter().enumerate();
    let calls = calls.map(|(n, id)| FunctionCall::new(id, "slow", json!({"n": n}).to_string()));
    let first = answer(calls.map(Content::from).collect());
    let agent = ChatAgent::builder(FakeClient::new([first, say("done")])).tools(slow);
    let set = AgentHooks::new().interceptor(OneAtATime::default());
    let set = set.interceptor(guard.clone()).record_sink(records.sink());
    let agent = agent.middleware(set.middleware().unwrap()).build().unwrap();
    let end = play(agent.run("go"), false).await.end.unwrap();

    let texts: Vec<String> = (0..8).map(|n: i32| n.to_string()).collect();
    let expected = ids.iter().zip(&texts);
    let expected: Vec<_> = expected
        .map(|(id, text)| (id.as_str(), text.as_str()))
        .collect();
    assert_eq!(results(&end.messages), expected);
    for (number, record) in (0..).zip(records.all()) {
        assert_eq!(record.sequence, number);
    }
    for point in ["pre_tool_call", "post_tool_call"] {
        let events = guard.at(point);
        let mut seen: Vec<_> = events
            .iter()
            .map(|event| &event["tool_call"]["id"])
            .collect();
        seen.sort_by_key(ToString::to_string);
        assert_eq!(seen, ids.iter().collect::<Vec<_>>(), "{point}");
    }
}

/// The hooks hear of the end of the call. The text of a panic can have a secret, so they get only the name of the error.
#[tokio::test]
async fn a_tool_that_panics_has_its_last_event() {
    let guard = Allow::default();
    let broken = tool("broken", &[], |_| panic!("the password is 1234"));
    let client = FakeClient::new([asks("c1", "broken", "{}"), say("done")]);
    let agent = ChatAgent::builder(client).tools(broken);
    let agent = agent.middleware(hooks(guard.clone())).build().unwrap();
    let answer = play(agent.run("go"), false).await.end.unwrap();
    assert_eq!(answer.messages.last().unwrap().text(), "done");
    let events = guard.at("post_tool_call");
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0]["tool_result"],
        json!({"value": "ToolExecution", "is_error": true})
    );
}

/// The weather tool, and a person must allow each call.
fn careful(weather: &Weather) -> Tool {
    let mut spec = weather.tool.spec().clone();
    spec.needs_approval = true;
    Tool::from_parts(spec, weather.tool.runner().clone())
}

/// A person says yes after a restart. The yes is not the one of the hooks: they decide when the call really runs.
#[tokio::test]
async fn a_call_that_waited_for_a_person_goes_through_the_hooks_after_a_restart() {
    for is_allowed in [true, false] {
        for is_streamed in [false, true] {
            let (guard, weather) = (Allow::default(), Weather::new());
            let agent = |reply, set: AgentHooks| {
                let agent = ChatAgent::builder(FakeClient::new([reply])).name("desk");
                let agent = agent.tools(careful(&weather));
                agent.middleware(set.middleware().unwrap()).build().unwrap()
            };
            let session = Session::new();
            let first = AgentHooks::new().interceptor(guard.clone());
            let first = agent(asks_weather("Paris"), first);
            let run = first.run("weather?").session(&session);
            let asked = play(run, is_streamed).await.end.unwrap();
            assert_eq!(guard.at("pre_tool_call"), [Value::Null; 0]);
            assert_eq!(guard.at("post_tool_call"), [Value::Null; 0]);
            assert_eq!(guard.at("output").len(), 1);

            let yes = contents(&asked.messages).into_iter();
            let yes = yes.filter_map(|one| one.to_approval_response(true).ok());
            let yes = Message::new(Role::USER, yes.collect());
            let session = reloaded(&session);
            let mut second = AgentHooks::new().interceptor(guard.clone());
            if !is_allowed {
                second = second.interceptor(deny("pre_tool_call", "tool_blocked"));
            }
            let second = agent(say("done"), second);
            let run = second.run([yes]).session(&session);
            let end = play(run, is_streamed).await.end.unwrap();
            assert_eq!(end.messages.last().unwrap().text(), "done");
            let calls = guard.at("pre_tool_call");
            assert_eq!(calls.len(), 1);
            assert_eq!(calls[0]["tool_call"]["args"], json!({"location": "Paris"}));
            assert_eq!(weather.places().len(), usize::from(is_allowed));
            assert_eq!(guard.at("post_tool_call").len(), usize::from(is_allowed));
        }
    }
}

/// The two middleware of one run find each other also when the hooks are shared by several agents.
#[tokio::test]
async fn agents_that_share_hooks_have_their_own_sessions() {
    let records = Records::default();
    let set = AgentHooks::new().interceptor(Allow::default());
    let set = set.record_sink(records.sink()).middleware().unwrap();
    let inner = ChatAgent::builder(FakeClient::new([say("inner answer")])).name("inner");
    let inner = inner.middleware(set.clone()).build().unwrap();
    let call = asks("c1", "inner", r#"{"task": "help"}"#);
    let outer = ChatAgent::builder(FakeClient::new([call, say("done")]));
    let outer = outer.tools(inner.as_tool().build().unwrap());
    let outer = outer.middleware(set).build().unwrap();
    let answer = play(outer.run("go"), false).await.end.unwrap();
    assert_eq!(results(&answer.messages), [("c1", "inner answer")]);
    let all = records.all();
    let first = Arc::<str>::from(all[0].session_id.as_str());
    let inner = all.iter().filter(|one| *one.session_id != *first).count();
    assert_eq!((all.len() - inner, inner), (10, 6));
}
