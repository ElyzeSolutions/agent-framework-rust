//! The limit of time. The tests move the clock.

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use agent_framework_core::{Clock, Session, keys};
use agent_framework_testkit::{
    BROKE_OUT, FakeClient, ManualClock, Play, answer, options, say, tool,
};

use super::{empty_call, function_calls};

const STEP: Duration = Duration::from_secs(10);

/// Each reading of the time takes 10 seconds.
struct SlowClock(ManualClock);

impl Clock for SlowClock {
    fn now(&self) -> Instant {
        let now = self.0.now();
        self.0.advance(STEP);
        now
    }

    fn wall(&self) -> SystemTime {
        self.0.wall()
    }
}

async fn tool_takes_all_time(is_streamed: bool) {
    let clock = ManualClock::new();
    let step = tool("step", &[], {
        let clock = clock.clone();
        move |_| {
            clock.advance(STEP);
            "done".to_owned()
        }
    });
    let client = FakeClient::new([
        answer(vec![empty_call("c1", "step")]),
        answer(vec![empty_call("c2", "step")]),
        say("giving up"),
    ]);
    let play = Play::new(&client, options(std::slice::from_ref(&step))).config(|config| {
        config.limits.model_calls = 10;
        config.limits.time = Some(Duration::from_secs(5));
        config.clock = Arc::new(clock);
    });
    let played = play.run(is_streamed).await;
    assert_eq!((step.call_count(), client.calls()), (1, 2));
    assert!(played.response().text().ends_with(BROKE_OUT));
}

#[tokio::test]
async fn test_max_duration_seconds_non_streaming_triggers_graceful_degradation() {
    tool_takes_all_time(false).await;
}

#[tokio::test]
async fn test_max_duration_seconds_streaming_triggers_graceful_degradation() {
    tool_takes_all_time(true).await;
}

#[tokio::test]
async fn test_duration_expiry_drops_unexecutable_provider_call() {
    for is_streamed in [false, true] {
        let op = tool("op", &[], |_| "done".to_owned());
        let call = || answer(vec![empty_call("op1", "op")]);
        let client = FakeClient::new([call(), call(), say("fallback")]);
        let play = Play::new(&client, options(std::slice::from_ref(&op))).config(|config| {
            config.limits.time = Some(Duration::from_secs(1));
            config.clock = Arc::new(SlowClock(ManualClock::new()));
        });
        let played = play.run(is_streamed).await;
        let response = played.response();
        assert_eq!(response.text(), BROKE_OUT);
        assert_eq!(function_calls(&response.messages).len(), 0);
        assert_eq!((op.call_count(), client.calls()), (0, 1));
    }
}

#[tokio::test]
async fn test_plain_session_multiturn_has_isolated_budget_state_per_invocation() {
    let op = tool("op", &[], |_| "done".to_owned());
    let client = FakeClient::new([say("first"), say("second")]);
    let session = Session::new();
    for text in ["first", "second"] {
        let play = Play::new(&client, options(std::slice::from_ref(&op))).session(&session);
        let play = play.config(|config| config.limits.time = Some(Duration::from_secs(100)));
        assert_eq!(play.whole().await.unwrap().response.text(), text);
        assert!(!session.contains(keys::BUDGET));
    }
}
