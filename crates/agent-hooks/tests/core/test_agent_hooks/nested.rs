//! An agent inside of another one.

use agent_framework_agent::ChatAgent;
use agent_framework_agent_hooks::AgentHooks;
use agent_framework_core::types::{JsonMap, Message};
use agent_framework_core::{
    AgentContext, AgentExt, ChatContext, MiddlewareSet, Session, Tool, from_fn,
};
use agent_framework_testkit::{FakeClient, in_time, say};
use serde_json::json;
use std::sync::{Arc, Mutex};

use crate::guards::{Allow, FULL_TOOL_RUN, PLAIN_RUN, Records, deny};
use crate::runs::{asks, history, hooks, play, stored};

/// An agent with the name `sub` and an own history in the session.
fn sub_agent(middleware: MiddlewareSet) -> ChatAgent {
    let agent = ChatAgent::builder(FakeClient::default()).name("sub");
    let agent = agent.provider(history("inner_history"));
    agent.middleware(middleware).build().unwrap()
}

fn as_tool(agent: &ChatAgent) -> Tool {
    agent.as_tool().shares_session().build().unwrap()
}

fn asks_sub(id: &str, task: &str) -> agent_framework_core::types::ChatResponse {
    asks(id, "sub", &format!(r#"{{"task": "{task}"}}"#))
}

#[tokio::test]
async fn test_nested_agents_with_their_own_trios_stay_isolated() {
    let (outer, inner) = (Records::default(), Records::default());
    let with = |records: &Records| {
        let hooks = AgentHooks::new().interceptor(Allow::default());
        hooks.record_sink(records.sink()).middleware().unwrap()
    };
    let inner_agent = ChatAgent::builder(FakeClient::default()).name("inner");
    let inner_agent = inner_agent.middleware(with(&inner)).build().unwrap();
    let schema = json!({"type": "object", "properties": {"question": {"type": "string"}}});
    let ask = Tool::with_schema("ask_inner", "", schema, move |arguments: JsonMap, _| {
        let agent = inner_agent.clone();
        async move {
            let question = arguments["question"].as_str().unwrap_or_default();
            agent.run(question).await.map(|answer| answer.text())
        }
    });
    let call = asks("c8", "ask_inner", r#"{"question": "hi"}"#);
    let client = FakeClient::new([call, say("Final response")]);
    let agent = ChatAgent::builder(client).name("outer").tools(ask);
    let agent = agent.middleware(with(&outer)).build().unwrap();
    let answer = play(agent.run("go ask the inner agent"), false).await;
    let answer = answer.end.unwrap();
    assert_eq!(answer.messages.last().unwrap().text(), "Final response");
    assert_eq!(outer.points(), FULL_TOOL_RUN);
    assert_eq!(inner.points(), PLAIN_RUN);
    assert_ne!(outer.all()[0].session_id, inner.all()[0].session_id);
}

/// The inner run ended and its own hooks had nothing against it. So its history stays, whatever happens to the outer one.
#[tokio::test]
async fn test_outer_deny_never_drops_permitted_nested_run_history() {
    for is_streamed in [false, true] {
        let session = Session::new();
        let client = FakeClient::new([asks_sub("c1", "look this up"), say("outer summary")]);
        let agent = ChatAgent::builder(client).name("outer");
        let agent = agent.tools(as_tool(&sub_agent(MiddlewareSet::new())));
        let agent = agent.middleware(hooks(deny("output", "egress_blocked")));
        let agent = agent.build().unwrap();
        let run = agent.run("go delegate").session(&session);
        assert_eq!(play(run, is_streamed).await.reason(), "egress_blocked");
        let expected = ["look this up", "test response - look this up"];
        assert_eq!(stored(&session, "inner_history"), expected);
        assert_eq!(stored(&session, "in_memory"), [""; 0]);
    }
}

#[tokio::test]
async fn test_second_sub_agent_call_in_one_outer_run_reads_fresh_history() {
    let session = Session::new();
    let seen = Arc::<Mutex<Vec<Vec<String>>>>::default();
    let copy = Arc::clone(&seen);
    let looks = from_fn(move |context: &mut ChatContext, next| {
        let texts = context.request.messages.visible().map(Message::text);
        copy.lock().unwrap().push(texts.collect());
        Box::pin(async move { next.run(context).await })
    });
    let sub = sub_agent(MiddlewareSet::new().with_chat(looks));
    let calls = [
        asks_sub("c1", "task one"),
        asks_sub("c2", "task two"),
        say("outer summary"),
    ];
    let agent = ChatAgent::builder(FakeClient::new(calls)).name("outer");
    let agent = agent
        .tools(as_tool(&sub))
        .middleware(hooks(Allow::default()));
    let agent = agent.build().unwrap();
    let run = agent.run("go delegate twice").session(&session);
    let answer = play(run, false).await.end.unwrap();
    assert_eq!(answer.messages.last().unwrap().text(), "outer summary");
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen[0], ["task one"]);
    assert_eq!(
        seen[1],
        ["task one", "test response - task one", "task two"]
    );
}

/// A middleware inside of the hooks can start an agent too. That run is not a part of the outer one.
#[tokio::test]
async fn test_middleware_initiated_sub_agent_history_survives_outer_deny() {
    for (is_streamed, is_before) in [(false, false), (false, true), (true, false), (true, true)] {
        let session = Session::new();
        let (sub, copy) = (sub_agent(MiddlewareSet::new()), session.clone());
        let delegates = from_fn(move |context: &mut AgentContext, next| {
            let (sub, session) = (sub.clone(), copy.clone());
            Box::pin(async move {
                if is_before {
                    in_time(sub.run("delegated task").session(&session)).await?;
                }
                next.run(context).await?;
                if !is_before {
                    // A session has one run at a time.
                    context.response().await?;
                    in_time(sub.run("delegated task").session(&session)).await?;
                }
                Ok(())
            })
        });
        let hooks = hooks(deny("output", "egress_blocked")).with_agent(delegates);
        let agent = ChatAgent::builder(FakeClient::default()).name("outer");
        let agent = agent.middleware(hooks).build().unwrap();
        let run = agent.run("go delegate").session(&session);
        assert_eq!(play(run, is_streamed).await.reason(), "egress_blocked");
        let expected = ["delegated task", "test response - delegated task"];
        assert_eq!(stored(&session, "inner_history"), expected);
        assert_eq!(stored(&session, "in_memory"), [""; 0]);
    }
}
