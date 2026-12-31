//! A stream waits until the hooks allowed the whole answer.

use agent_framework_agent_hooks::AgentHooks;
use agent_framework_core::AgentExt;
use agent_framework_testkit::{FakeClient, Reply, in_time, update};
use futures_util::StreamExt;

use crate::guards::{Allow, FULL_TOOL_RUN, Records, change, crash, deny};
use crate::runs::{Weather, agent, asks_weather, hooks, play, weather_agent};

#[tokio::test]
async fn test_streaming_buffers_until_all_verdicts_permit() {
    let (records, weather) = (Records::default(), Weather::new());
    let parts = vec![update(vec!["Final ".into()]), update(vec!["answer".into()])];
    let client = FakeClient::new([Reply::from(asks_weather("Seattle")), parts.into()]);
    let hooks = AgentHooks::new().interceptor(Allow::default());
    let hooks = hooks.record_sink(records.sink()).middleware().unwrap();
    let agent = weather_agent(&client, &weather, hooks);
    let mut stream = agent.run("get the weather").stream();
    let mut text = in_time(stream.next()).await.unwrap().unwrap().text();
    // Everything was decided before the first update.
    assert_eq!(records.points(), FULL_TOOL_RUN);
    while let Some(update) = in_time(stream.next()).await {
        text += &update.unwrap().text();
    }
    let answer = in_time(stream.finish()).await.unwrap();
    assert_eq!(records.points(), FULL_TOOL_RUN);
    assert_eq!(text, "Final answer");
    assert_eq!(answer.messages.last().unwrap().text(), "Final answer");
    assert_eq!(weather.places(), ["Seattle"]);
}

#[tokio::test]
async fn test_streaming_output_deny_releases_nothing() {
    let records = Records::default();
    let hooks = AgentHooks::new().interceptor(deny("output", "egress_blocked"));
    let hooks = hooks.record_sink(records.sink()).middleware().unwrap();
    let agent = agent(&FakeClient::default(), hooks);
    assert_eq!(
        play(agent.run("hello"), true).await.reason(),
        "egress_blocked"
    );
    let points = records.points();
    assert_eq!(points.last(), Some(&"agent_shutdown"));
    let ends = points.iter().filter(|point| **point == "agent_shutdown");
    assert_eq!(ends.count(), 1);
}

#[tokio::test]
async fn test_streaming_post_model_call_deny_releases_nothing() {
    let hooks = hooks(deny("post_model_call", "response_blocked"));
    let agent = agent(&FakeClient::default(), hooks);
    assert_eq!(
        play(agent.run("hello"), true).await.reason(),
        "response_blocked"
    );
}

#[tokio::test]
async fn test_streaming_output_transform_rewrites_updates() {
    let hooks = hooks(change("output", "$target.content", "[masked]"));
    let agent = agent(&FakeClient::default(), hooks);
    let answer = play(agent.run("hello"), true).await.answer(true);
    assert_eq!(answer.text(), "[masked]");
}

#[tokio::test]
async fn test_streaming_requires_no_partial_enforcement_on_error() {
    let records = Records::default();
    let hooks = AgentHooks::new().interceptor(crash("output"));
    let hooks = hooks.record_sink(records.sink()).middleware().unwrap();
    let agent = agent(&FakeClient::default(), hooks);
    let reason = play(agent.run("hello"), true).await.reason();
    assert_eq!(reason, "host_error:interceptor_failed");
    assert_eq!(records.points().last(), Some(&"agent_shutdown"));
}
