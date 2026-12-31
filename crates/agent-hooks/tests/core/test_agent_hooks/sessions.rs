//! Sessions, modes and approvals of the contract, and sets that somebody took apart.

use std::collections::HashSet;

use agent_framework_agent_hooks::sdk::{
    AgentContextBuilder, ApprovalOutcome, ApprovalRequest, ApprovalResolution, ApprovalResolver,
    EnforcementMode, InterceptionEmitter, Verdict,
};
use agent_framework_agent_hooks::{AgentHooks, HostSession};
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{AgentExt, MiddlewareSet};
use agent_framework_testkit::{FakeClient, say};
use async_trait::async_trait;

use crate::guards::{Allow, PLAIN_RUN, Records, deny, guard, points};
use crate::runs::{Weather, agent, asks_weather, hooks, play, weather_agent};

/// Says yes to every question.
pub struct ApproveAll;

#[async_trait]
impl ApprovalResolver for ApproveAll {
    async fn resolve(&self, request: ApprovalRequest<'_>) -> ApprovalResolution {
        ApprovalResolution {
            outcome: ApprovalOutcome::Approve,
            context_identity: request.context_identity,
            verdict: Some(Verdict::allow()),
        }
    }
}

#[tokio::test]
async fn test_concurrent_runs_are_isolated() {
    let records = Records::default();
    let hooks = AgentHooks::new().interceptor(Allow::default());
    let hooks = hooks.record_sink(records.sink()).middleware().unwrap();
    let agent = agent(&FakeClient::default(), hooks);
    let (first, second) = (
        play(agent.run("first"), false),
        play(agent.run("second"), false),
    );
    let (first, second) = tokio::join!(first, second);
    assert_eq!(first.end.unwrap().text(), "test response - first");
    assert_eq!(second.end.unwrap().text(), "test response - second");
    let all = records.all();
    let sessions: HashSet<_> = all.iter().map(|record| &record.session_id).collect();
    assert_eq!(sessions.len(), 2);
    for session in sessions {
        let mut own = all.clone();
        own.retain(|record| record.session_id == *session);
        assert_eq!(points(&own), PLAIN_RUN);
        let numbers: Vec<_> = own.iter().map(|record| record.sequence).collect();
        assert_eq!(numbers, [0, 1, 2, 3, 4, 5]);
    }
}

#[tokio::test]
async fn test_host_owned_session_spans_runs() {
    let records = Records::default();
    let mut emitter = InterceptionEmitter::new(EnforcementMode::Enforce, None);
    emitter.register(Box::new(Allow::default()));
    emitter.set_record_sink(records.sink());
    let builder = AgentContextBuilder::new("host-agent", "agent-framework", "session-1");
    let session = HostSession::new(emitter, builder);
    let agent = agent(&FakeClient::default(), session.middleware());
    let start = session.emit(|builder| builder.agent_startup(Vec::new()));
    start.await.unwrap();
    play(agent.run("first turn"), false).await.end.unwrap();
    play(agent.run("second turn"), false).await.end.unwrap();
    let end = session.emit(|builder| builder.agent_shutdown("completed"));
    end.await.unwrap();
    let turn = &PLAIN_RUN[1..5];
    let expected = [&PLAIN_RUN[..1], turn, turn, &PLAIN_RUN[5..]].concat();
    assert_eq!(records.points(), expected);
    for (number, record) in (0..).zip(records.all()) {
        assert_eq!(
            (record.session_id.as_str(), record.sequence),
            ("session-1", number)
        );
    }
}

#[tokio::test]
async fn test_liftable_deny_is_resolved_through_the_approval_seam() {
    let (records, weather) = (Records::default(), Weather::new());
    let client = FakeClient::new([asks_weather("Seattle"), say("Final response")]);
    let asks_somebody = guard("pre_tool_call", |_| {
        Verdict::escalate(Some("needs_approval".to_owned()), None)
    });
    let hooks = AgentHooks::new()
        .interceptor(asks_somebody)
        .resolver(ApproveAll);
    let hooks = hooks.record_sink(records.sink()).middleware().unwrap();
    let agent = weather_agent(&client, &weather, hooks);
    play(agent.run("get the weather"), false).await.end.unwrap();
    assert_eq!(weather.places(), ["Seattle"]);
    let mut lifted = records.all();
    lifted.retain(|record| record.resolved_by == Some("approval"));
    assert_eq!(points(&lifted), ["pre_tool_call"]);
}

#[tokio::test]
async fn test_evaluate_only_records_but_never_blocks() {
    let (records, weather) = (Records::default(), Weather::new());
    let client = FakeClient::new([asks_weather("Seattle"), say("Final response")]);
    let hooks = AgentHooks::new().interceptor(deny("pre_tool_call", "would_block"));
    let hooks = hooks.mode(EnforcementMode::EvaluateOnly);
    let hooks = hooks.record_sink(records.sink()).middleware().unwrap();
    let agent = weather_agent(&client, &weather, hooks);
    play(agent.run("get the weather"), false).await.end.unwrap();
    assert_eq!(weather.places(), ["Seattle"]);
    let mut no = records.all();
    no.retain(|record| !record.verdict.decision.permits());
    assert_eq!(points(&no), ["pre_tool_call"]);
    assert_eq!(no[0].mode, EnforcementMode::EvaluateOnly);
}

/// Python cannot install a part of a set through its public API. Here the lists of a set are public, so the check at run time counts.
#[tokio::test]
async fn test_chat_seam_without_run_state_fails_closed() {
    let client = FakeClient::default();
    let set = MiddlewareSet {
        chat: hooks(Allow::default()).chat,
        ..MiddlewareSet::new()
    };
    let agent = agent(&client, set);
    let error = play(agent.run("hi"), false).await.error();
    let expected = "without an active agent-hooks run";
    assert!(error.message().contains(expected), "{error}");
    assert_eq!(client.calls(), 0);
}

#[tokio::test]
async fn test_function_seam_without_run_state_blocks_tool() {
    let weather = Weather::new();
    let client = FakeClient::new([asks_weather("Seattle"), say("Final response")]);
    let set = MiddlewareSet {
        tool: hooks(Allow::default()).tool,
        ..MiddlewareSet::new()
    };
    let agent = weather_agent(&client, &weather, set);
    let error = play(agent.run("get the weather"), false).await.error();
    assert_eq!(error.kind(), ErrorKind::MiddlewareFailure);
    let expected = "without an active agent-hooks run";
    assert!(error.message().contains(expected), "{error}");
    assert_eq!(weather.places(), [""; 0]);
    assert_eq!(client.calls(), 1);
}

/// Python also compares the parts of two sets, because it keeps one pipeline between runs. There is no such pipeline here.
#[tokio::test]
async fn test_fresh_bundle_per_run_is_not_conflated_by_pipeline_caching() {
    let guard = Allow::default();
    let agent = agent(&FakeClient::default(), MiddlewareSet::new());
    for text in ["one", "two"] {
        let run = agent.run(text).middleware(hooks(guard.clone()));
        let answer = play(run, false).await.end.unwrap();
        assert_eq!(answer.text(), format!("test response - {text}"));
    }
    assert_eq!(guard.at("output").len(), 2);
}

#[tokio::test]
async fn test_stacked_trios_fail_loudly() {
    let client = FakeClient::default();
    let both = [Records::default(), Records::default()];
    let mut set = MiddlewareSet::new();
    for records in &both {
        let hooks = AgentHooks::new().interceptor(Allow::default());
        set.extend(hooks.record_sink(records.sink()).middleware().unwrap());
    }
    let agent = agent(&client, set);
    let error = play(agent.run("hello"), false).await.error();
    assert!(error.message().contains("owned by a different"), "{error}");
    assert_eq!(client.calls(), 0);
    for records in both {
        assert_eq!(
            records.points(),
            ["agent_startup", "input", "agent_shutdown"]
        );
    }
}
