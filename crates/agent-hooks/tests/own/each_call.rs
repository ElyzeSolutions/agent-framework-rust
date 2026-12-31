//! A history that is saved after each model call: the last text of a run waits for `output`, and everything before it does not.

use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_agent_hooks::sdk::{AgentContext, Interceptor, Verdict};
use agent_framework_core::types::{ChatResponse, Message};
use agent_framework_core::{AgentContext as AgentCall, AgentExt, MiddlewareSet, Session, from_fn};
use agent_framework_testkit::{
    Decision, FakeClient, Inbox, broken_pair, checks_output, describe, saved_history, say,
};
use serde_json::{Value, json};

use crate::guards::{Allow, deny, guard, transform};
use crate::runs::{Ended, Weather, asks_weather, hooks, play};

/// What the history has before the last text.
const TOOL_ROUND: [&str; 3] = [
    "user:text:weather?",
    "assistant:function_call:call_1",
    "tool:function_result:call_1",
];

/// One run that saves each call: how it ended, and its history.
async fn run(
    middleware: MiddlewareSet,
    answers: impl IntoIterator<Item = ChatResponse>,
    is_streamed: bool,
) -> (Ended, Vec<String>, FakeClient) {
    let (session, client) = (Session::new(), FakeClient::new(answers));
    let agent = ChatAgent::builder(client.clone()).tools(Weather::new().tool);
    let agent = agent.save_each_call(true).middleware(middleware);
    let agent = agent.build().unwrap();
    let end = play(agent.run("weather?").session(&session), is_streamed).await;
    (end, describe(&saved_history(&session)), client)
}

/// The history after a run with one tool call.
async fn saved(guard: impl Interceptor + 'static, is_streamed: bool) -> Vec<String> {
    let answers = [asks_weather("Paris"), say("private")];
    run(hooks(guard), answers, is_streamed).await.1
}

/// Changes the list of the messages in the answer.
fn rewrites(change: fn(&mut Vec<Value>)) -> impl Interceptor + 'static {
    guard("output", move |context: &AgentContext| {
        let mut messages = context["target"]["content"].as_array().unwrap().clone();
        change(&mut messages);
        transform("$target.content", messages)
    })
}

/// The history after the round with the tool.
fn after_tool(texts: &[&str]) -> Vec<String> {
    let texts = texts.iter().map(|text| format!("assistant:text:{text}"));
    TOOL_ROUND
        .map(str::to_owned)
        .into_iter()
        .chain(texts)
        .collect()
}

#[tokio::test]
async fn a_refused_last_text_is_not_in_the_history() {
    for is_streamed in [false, true] {
        let answers = [say("private")];
        let (end, saved, _) = run(hooks(deny("output", "no")), answers, is_streamed).await;
        assert_eq!(end.reason(), "no");
        assert_eq!(saved, ["user:text:weather?"]);
    }
}

/// The tool did its work, so the history has it, also without the last text.
#[tokio::test]
async fn a_refused_last_text_leaves_the_calls_before_it() {
    for is_streamed in [false, true] {
        assert_eq!(saved(deny("output", "no"), is_streamed).await, TOOL_ROUND);
    }
}

#[tokio::test]
async fn an_allowed_last_text_is_saved_once() {
    for is_streamed in [false, true] {
        let saved = saved(Allow::default(), is_streamed).await;
        assert_eq!(saved, after_tool(&["private"]));
    }
}

/// The hook gives back the whole run. The history has the call and its result already.
#[tokio::test]
async fn a_changed_last_text_is_saved_without_the_calls_before_it() {
    let last = |messages: &mut Vec<Value>| messages[2]["content"] = json!("clean");
    let more = |messages: &mut Vec<Value>| {
        messages[2]["content"] = json!("clean");
        messages.push(json!({"role": "assistant", "content": "more"}));
    };
    let gone = |messages: &mut Vec<Value>| messages.truncate(2);
    let only = |messages: &mut Vec<Value>| {
        messages.drain(..2);
        messages[0]["content"] = json!("clean");
    };
    for is_streamed in [false, true] {
        let played = saved(rewrites(last), is_streamed).await;
        assert_eq!(played, after_tool(&["clean"]));
        let played = saved(rewrites(more), is_streamed).await;
        assert_eq!(played, after_tool(&["clean", "more"]));
        assert_eq!(saved(rewrites(gone), is_streamed).await, TOOL_ROUND);
        let played = saved(rewrites(only), is_streamed).await;
        assert_eq!(played, after_tool(&["clean"]));
        let all = guard("output", |_: &AgentContext| {
            transform("$target.content", "clean")
        });
        assert_eq!(saved(all, is_streamed).await, after_tool(&["clean"]));
    }
}

/// `post_model_call` changes the text, and then `output` refuses it or changes it again.
#[tokio::test]
async fn both_hooks_decide_about_the_last_text() {
    let both = |refuses: bool| {
        guard("post_model_call", move |context: &AgentContext| {
            let is_last = context["target"]["content"] == json!("private");
            if is_last && refuses {
                return Verdict::deny(Some("no".to_owned()), None);
            }
            if is_last {
                return transform("$target.content", "first");
            }
            Verdict::allow()
        })
    };
    let after = |interceptor| {
        let hooks = agent_framework_agent_hooks::AgentHooks::new().interceptor(both(false));
        hooks.interceptor(interceptor).middleware().unwrap()
    };
    let answers = || [asks_weather("Paris"), say("private")];
    // The second model call is refused as a whole, with the result that it got.
    assert_eq!(saved(both(true), false).await, TOOL_ROUND[..2]);
    let (_, saved, _) = run(after(deny("output", "no")), answers(), false).await;
    assert_eq!(saved, TOOL_ROUND);
    let (_, saved, _) = run(hooks(both(false)), answers(), false).await;
    assert_eq!(saved, after_tool(&["first"]));
}

/// A person writes while the model answers, so the run goes on. The text before is not the last one, and the model needs it.
#[tokio::test]
async fn a_text_before_a_late_message_does_not_wait() {
    for (is_allowed, last) in [(true, Some("assistant:text:two")), (false, None)] {
        let (session, inbox) = (Session::new(), Inbox::new());
        inbox.put_at_close("m1", Message::user("and then?"));
        let client = FakeClient::new([say("one"), say("two")]);
        let set = if is_allowed {
            hooks(Allow::default())
        } else {
            hooks(deny("output", "no"))
        };
        let agent = ChatAgent::builder(client.clone()).save_each_call(true);
        let agent = agent.middleware(set).build().unwrap();
        let run = agent.run("go").session(&session);
        let end = play(run.late_messages(Arc::new(inbox)), false).await;
        assert_eq!(end.end.is_ok(), is_allowed);
        let before = ["user:text:go", "assistant:text:one", "user:text:and then?"];
        assert_eq!(describe(client.requests()[1].messages.visible()), before);
        let expected: Vec<&str> = before.into_iter().chain(last).collect();
        assert_eq!(describe(&saved_history(&session)), expected);
    }
}

/// A middleware behind the hooks starts the agent again. The next round sees the round before, and only the last text waits.
#[tokio::test]
async fn a_round_sees_the_round_before() {
    for is_allowed in [true, false] {
        let twice = from_fn(|context: &mut AgentCall, next| {
            Box::pin(async move {
                next.run(context).await?;
                context.response().await?;
                context.request.input = vec![Message::user("again")];
                context.reply = None;
                next.run(context).await
            })
        });
        let set = if is_allowed {
            hooks(Allow::default())
        } else {
            hooks(deny("output", "no"))
        };
        let answers = [say("one"), say("two")];
        let (end, saved, client) = run(set.with_agent(twice), answers, false).await;
        assert_eq!(end.end.is_ok(), is_allowed);
        let before = [
            "user:text:weather?",
            "assistant:text:one",
            "user:text:again",
        ];
        assert_eq!(describe(client.requests()[1].messages.visible()), before);
        let last = is_allowed.then_some("assistant:text:two");
        let expected: Vec<&str> = before.into_iter().chain(last).collect();
        assert_eq!(saved, expected);
    }
}

/// A check around the hooks has the last word about everything. It took the call away here, and the next request has no result without
/// its call.
#[tokio::test]
async fn a_check_around_the_hooks_decides_after_them() {
    let private = after_tool(&["private"]);
    let private: Vec<&str> = private.iter().map(String::as_str).collect();
    let clean = [TOOL_ROUND[0], TOOL_ROUND[2], "assistant:text:clean"];
    for (decision, expected) in [
        (Decision::Allow, private.as_slice()),
        (Decision::Change("clean"), &clean),
        (Decision::Refuse("no"), &[]),
    ] {
        let mut set = MiddlewareSet::new().with_agent(checks_output(decision));
        set.extend(hooks(Allow::default()));
        let answers = [asks_weather("Paris"), say("private"), say("next")];
        let (session, client) = (Session::new(), FakeClient::new(answers));
        let agent = ChatAgent::builder(client.clone()).tools(Weather::new().tool);
        let agent = agent.save_each_call(true).middleware(set).build().unwrap();
        play(agent.run("weather?").session(&session), false).await;
        let saved = describe(&saved_history(&session));
        assert_eq!(saved, expected, "{decision:?}");
        play(agent.run("next?").session(&session), false).await;
        let requests = client.requests();
        let last = requests[2].messages.visible();
        assert_eq!(broken_pair(last), None, "{decision:?}");
    }
}
