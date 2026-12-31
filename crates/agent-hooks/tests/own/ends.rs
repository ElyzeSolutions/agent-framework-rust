//! A run that somebody stops or drops, and hooks that never answer.

use std::future::pending;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_agent_hooks::AgentHooks;
use agent_framework_agent_hooks::sdk::{
    AgentContext, ApprovalRequest, ApprovalResolution, ApprovalResolver, Interceptor, Verdict,
};
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{AgentExt, Session, StopToken};
use agent_framework_testkit::{FakeClient, in_time, results, say};
use async_trait::async_trait;
use serde_json::Value;
use tokio::sync::Notify;

use crate::guards::{Allow, guard};
use crate::runs::{Weather, asks_weather, play, stored, weather_agent};

/// All points of a run before its last event.
const POINTS: [&str; 7] = [
    "agent_startup",
    "input",
    "pre_model_call",
    "post_model_call",
    "pre_tool_call",
    "post_tool_call",
    "output",
];

/// Never answers at one point.
struct Hangs {
    point: &'static str,
    is_reached: Arc<Notify>,
}

impl Hangs {
    fn at(point: &'static str) -> Self {
        Self {
            point,
            is_reached: Arc::default(),
        }
    }
}

#[async_trait]
impl Interceptor for Hangs {
    async fn intercept(&self, context: &AgentContext) -> Verdict {
        if context.get("interception_point").and_then(Value::as_str) == Some(self.point) {
            self.is_reached.notify_one();
            pending::<()>().await;
        }
        Verdict::allow()
    }
}

/// The reasons of all ends that the hooks heard of, as soon as there is one.
async fn ends(guard: &Allow) -> Vec<String> {
    let heard = async {
        while guard.at("agent_shutdown").is_empty() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    in_time(heard).await;
    // A second one would come right after the first one.
    tokio::time::sleep(Duration::from_millis(10)).await;
    let ends = guard.at("agent_shutdown").into_iter();
    ends.map(|event| event["summary"]["reason"].as_str().unwrap().to_owned())
        .collect()
}

/// How somebody ends a run while a hook thinks.
#[derive(Clone, Copy, Debug)]
enum By {
    Drop,
    Stop,
}

async fn end_early(point: &'static str, by: By, is_streamed: bool) {
    let (guard, weather, session) = (Allow::default(), Weather::new(), Session::new());
    let hangs = Hangs::at(point);
    let is_reached = Arc::clone(&hangs.is_reached);
    let set = AgentHooks::new().interceptor(guard.clone());
    let set = set.interceptor(hangs).timeout(None).middleware().unwrap();
    let client = FakeClient::new([asks_weather("Seattle"), say("done")]);
    let agent = weather_agent(&client, &weather, set);
    let (token, copy) = (StopToken::new(), session.clone());
    let stop = token.clone();
    let work = tokio::spawn(async move {
        let run = agent.run("weather?").session(&copy).stop(&stop);
        play(run, is_streamed).await.error()
    });
    in_time(is_reached.notified()).await;
    match by {
        By::Drop => {
            work.abort();
            assert!(work.await.unwrap_err().is_cancelled());
        }
        By::Stop => {
            token.stop("enough");
            let error = in_time(work).await.unwrap();
            assert_eq!(error.kind(), ErrorKind::Cancelled, "{point}: {error}");
        }
    }
    let ends = ends(&guard).await;
    assert_eq!(ends, ["cancelled"], "{point} {by:?} {is_streamed}");
    assert_eq!(stored(&session, "in_memory"), [""; 0]);
    let tool_ran = matches!(point, "post_tool_call" | "output");
    assert_eq!(weather.places().len(), usize::from(tool_ran), "{point}");
}

#[tokio::test]
async fn a_dropped_run_says_one_time_that_it_is_over() {
    for point in POINTS {
        for is_streamed in [false, true] {
            end_early(point, By::Drop, is_streamed).await;
        }
    }
}

#[tokio::test]
async fn a_stop_does_not_wait_for_a_hook() {
    for point in POINTS {
        for is_streamed in [false, true] {
            end_early(point, By::Stop, is_streamed).await;
        }
    }
}

/// A run that nobody ever read did not start, so there is nothing to tell.
#[tokio::test]
async fn a_run_that_nobody_reads_has_no_events() {
    let guard = Allow::default();
    let set = AgentHooks::new().interceptor(guard.clone());
    let set = set.middleware().unwrap();
    let agent = weather_agent(&FakeClient::default(), &Weather::new(), set);
    drop(agent.run("hi").stream());
    tokio::time::sleep(Duration::from_millis(10)).await;
    assert_eq!(guard.at("agent_startup").len(), 0);
    assert_eq!(guard.at("agent_shutdown").len(), 0);
}

#[tokio::test]
async fn a_hook_that_hangs_is_a_no_at_each_point() {
    for point in POINTS {
        for is_streamed in [false, true] {
            let guard = Allow::default();
            let set = AgentHooks::new().interceptor(guard.clone());
            let set = set.interceptor(Hangs::at(point));
            let set = set.timeout(Duration::from_millis(20)).middleware().unwrap();
            let client = FakeClient::new([asks_weather("Seattle"), say("done")]);
            let agent = weather_agent(&client, &Weather::new(), set);
            let reason = play(agent.run("weather?"), is_streamed).await.reason();
            assert!(reason.starts_with("host_error:"), "{point}: {reason}");
            assert_eq!(ends(&guard).await, ["error"], "{point}");
        }
    }
}

/// The answer was allowed already. So a hook that hangs at the last event delays it, and does not take it away.
#[tokio::test]
async fn a_hook_that_hangs_at_the_end_changes_nothing() {
    let set = AgentHooks::new().interceptor(Hangs::at("agent_shutdown"));
    let set = set.timeout(Duration::from_millis(20)).middleware().unwrap();
    let client = FakeClient::new([say("done")]);
    let agent = weather_agent(&client, &Weather::new(), set);
    let answer = play(agent.run("hi"), false).await.end.unwrap();
    assert_eq!(answer.text(), "done");
}

struct NeverAnswers;

#[async_trait]
impl ApprovalResolver for NeverAnswers {
    async fn resolve(&self, _: ApprovalRequest<'_>) -> ApprovalResolution {
        pending().await
    }
}

#[tokio::test]
async fn a_person_who_never_answers_is_a_no() {
    let weather = Weather::new();
    let asks = guard("pre_tool_call", |_: &AgentContext| {
        Verdict::escalate(Some("needs_approval".to_owned()), None)
    });
    let set = AgentHooks::new().interceptor(asks).resolver(NeverAnswers);
    let set = set.timeout(Duration::from_millis(20)).middleware().unwrap();
    let client = FakeClient::new([asks_weather("Seattle"), say("done")]);
    let agent = weather_agent(&client, &weather, set);
    let answer = play(agent.run("weather?"), false).await.end.unwrap();
    assert_eq!(weather.places(), [""; 0]);
    let result = results(&answer.messages)[0].1;
    assert!(result.contains("blocked by agent-hooks"), "{result}");
}
