//! What a hook can add, and what an error says.

use agent_framework_agent_hooks::sdk::{AgentContext, Verdict};
use agent_framework_core::types::Message;
use agent_framework_core::{AgentExt, Session};
use agent_framework_testkit::{FakeClient, partial, results, say};
use serde_json::{Value, json};

use crate::guards::{change, deny, guard, transform};
use crate::runs::{Weather, agent, asks_weather, hooks, play, stored, weather_agent};

const MIB: usize = 1024 * 1024;

#[tokio::test]
async fn a_change_adds_at_most_one_mib() {
    for (point, path) in [
        ("input", "$target.content"),
        ("pre_model_call", "$target[0].content"),
        ("post_model_call", "$target.content"),
        ("output", "$target.content"),
    ] {
        for (size, is_allowed) in [(MIB - 100, true), (MIB + 100, false)] {
            let session = Session::new();
            let guard = change(point, path, "x".repeat(size));
            let agent = agent(&FakeClient::new([say("hi")]), hooks(guard));
            let run = agent.run("hi").session(&session);
            let end = play(run, false).await.end;
            assert_eq!(end.is_ok(), is_allowed, "{point}");
            if let Err(error) = end {
                assert!(error.message().contains("too large"), "{error}");
                assert_eq!(stored(&session, "in_memory"), [""; 0]);
            }
        }
    }
}

/// The model and the caller read the reason of a hook. A mistake there must not fill the next request.
#[tokio::test]
async fn a_long_reason_is_cut() {
    let long = || Some("é".repeat(100_000));
    let guard = guard("pre_tool_call", move |_: &AgentContext| {
        Verdict::deny(long(), long())
    });
    let client = FakeClient::new([asks_weather("Paris"), say("done")]);
    let agent = weather_agent(&client, &Weather::new(), hooks(guard));
    let answer = play(agent.run("go"), false).await.end.unwrap();
    let result: Value = serde_json::from_str(results(&answer.messages)[0].1).unwrap();
    for name in ["reason", "message"] {
        let length = result[name].as_str().unwrap().len();
        assert!((1..=1024).contains(&length), "{name}: {length}");
    }
}

/// The hooks never saw the answer of a run that they stopped. So its error has only the counts.
#[tokio::test]
async fn the_error_of_a_blocked_run_has_nothing_of_its_answer() {
    for is_streamed in [false, true] {
        let client = FakeClient::new([asks_weather("Paris"), say("the secret answer")]);
        let agent = weather_agent(&client, &Weather::new(), hooks(deny("output", "no")));
        let error = play(agent.run("go"), is_streamed).await.error();
        for text in [format!("{error}"), format!("{error:?}")] {
            assert!(!text.contains("secret"), "{text}");
            assert!(!text.contains("Paris"), "{text}");
        }
        if error.detail::<agent_framework_core::PartialRun>().is_some() {
            let partial = partial(&error);
            assert_eq!(partial.messages, []);
            assert_eq!(partial.open_text, None);
        }
    }
}

/// The work grows with the length of the conversation, not with its square.
#[tokio::test]
async fn a_long_conversation_is_no_problem() {
    let messages = (0..20_000).map(|n| Message::user(format!("message {n}")));
    let messages: Vec<_> = messages.collect();
    let guard = guard("pre_model_call", |event: &AgentContext| {
        let mut list = event["target"].as_array().unwrap().clone();
        list.remove(10_000);
        list[10_000] = json!({"role": "user", "content": "changed"});
        transform("$target", list)
    });
    let client = FakeClient::new([say("done")]);
    let agent = agent(&client, hooks(guard));
    play(agent.run(messages), false).await.end.unwrap();
    let requests = client.requests();
    let texts: Vec<_> = requests[0].messages.visible().map(Message::text).collect();
    assert_eq!(texts.len(), 19_999);
    assert_eq!(
        texts[9_999..10_002],
        ["message 9999", "changed", "message 10002"]
    );
}
