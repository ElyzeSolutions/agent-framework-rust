//! The span of a run has the tokens of all its requests.

use agent_framework_core::AgentExt as _;
use agent_framework_core::telemetry::names;
use agent_framework_core::types::{ChatResponse, UsageDetails};
use agent_framework_testkit::{FakeClient, SpanRecord, in_time, say};

use super::{Probe, agent, costs, wants_weather, weather};

const NAMES: [&str; 4] = [
    names::INPUT_TOKENS,
    names::OUTPUT_TOKENS,
    names::CACHE_READ_TOKENS,
    names::REASONING_TOKENS,
];

fn tokens(span: &SpanRecord) -> Vec<Option<i64>> {
    let number = |name| span.get(name).map(|text| text.parse().unwrap());
    NAMES.into_iter().map(number).collect()
}

fn with_all(mut response: ChatResponse, counts: [i64; 4]) -> ChatResponse {
    let [input, output, cached, thought] = counts;
    let usage = UsageDetails::new()
        .with(UsageDetails::INPUT, input)
        .with(UsageDetails::OUTPUT, output)
        .with(UsageDetails::CACHE_READ, cached)
        .with(UsageDetails::REASONING, thought);
    response.usage_details = Some(usage);
    response
}

#[tokio::test]
async fn test_agent_invoke_span_aggregates_usage_across_tool_calls() {
    let probe = Probe::new(false);
    let first = [2239, 192, 100, 25];
    let second = [2569, 99, 200, 0];
    let client = FakeClient::new([
        with_all(wants_weather(), first),
        with_all(say("The weather in Seattle is sunny."), second),
    ]);
    let agent = agent(&client).build().unwrap();
    let run = agent.run("What is the weather in Seattle?").tool(weather());
    in_time(run.value(probe.telemetry.clone())).await.unwrap();
    let chats: Vec<_> = probe.spans("chat").iter().map(tokens).collect();
    assert_eq!(chats, [first.map(Some), second.map(Some)]);
    let sum = [2239 + 2569, 192 + 99, 100 + 200, 25].map(Some);
    assert_eq!(tokens(&probe.run()), sum);
}

#[tokio::test]
async fn test_agent_invoke_span_usage_single_call() {
    let probe = Probe::new(false);
    let client = FakeClient::new([costs(say("Hello!"), 100, 50)]);
    let agent = agent(&client).build().unwrap();
    in_time(agent.run("Hi").value(probe.telemetry.clone()))
        .await
        .unwrap();
    assert_eq!(tokens(&probe.run()), [Some(100), Some(50), None, None]);
}

/// The last request without tools counts too. In the Python test it has no tokens, so the sum there is the one of the first request.
#[tokio::test]
async fn test_agent_invoke_span_aggregates_usage_on_max_iterations_exhaustion() {
    let probe = Probe::new(false);
    let client = FakeClient::new([costs(wants_weather(), 500, 100)]).with_final(costs(
        say("I stop here."),
        300,
        60,
    ));
    let agent = agent(&client).tool_loop(|config| config.limits.model_calls = 1);
    let agent = agent.tools(weather()).build().unwrap();
    let run = agent.run("What is the weather in Seattle?");
    in_time(run.value(probe.telemetry.clone())).await.unwrap();
    assert_eq!(probe.spans("chat").len(), 2);
    assert_eq!(tokens(&probe.run()), [Some(800), Some(160), None, None]);
}
