//! A run waited in a session, and another process goes on with it. The limits count what it has used, with its pause.

use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use agent_framework_core::{Clock as _, Session, keys};
use agent_framework_testkit::{FakeClient, ManualClock, TestAgent, answer, reloaded, say, tool};
use serde_json::{Value, json};

use super::call;

/// A run with this budget in its session, and with 60 seconds for all. Its tool takes 10 seconds. The answer says how often it ran.
async fn runs_with(saved: impl FnOnce(f64) -> Value) -> u32 {
    let clock = ManualClock::new();
    let now = clock.wall().duration_since(UNIX_EPOCH).unwrap();
    let session = Session::new();
    session.set(keys::BUDGET, saved(now.as_secs_f64()));
    let session = reloaded(&session);
    let step = tool("step", &[], {
        let clock = clock.clone();
        move |_| {
            clock.advance(Duration::from_secs(10));
            "done".to_owned()
        }
    });
    let calls = || answer(vec![call("1", "step")]);
    let client = FakeClient::new([calls(), calls(), calls(), say("end")]);
    let agent = TestAgent::with_history(&client, std::slice::from_ref(&step)).config(|config| {
        config.limits.time = Some(Duration::from_secs(60));
        config.limits.model_calls = 5;
        config.clock = Arc::new(clock);
    });
    agent.run(&session, ["go"], false).await.end.unwrap();
    assert!(!session.contains(keys::BUDGET), "the run is at its end");
    step.call_count()
}

#[tokio::test]
async fn the_time_before_a_pause_and_the_pause_count() {
    let fresh = json!({"elapsed_seconds": 0.0});
    assert_eq!(runs_with(|_| fresh).await, 3);
    let used = |now: f64| json!({"elapsed_seconds": 25.0, "paused_at": now - 20.0});
    assert_eq!(runs_with(used).await, 2, "15 seconds are left");
}

/// The clock of the new machine is behind, so the pause seems to be in the future.
#[tokio::test]
async fn a_pause_in_the_future_takes_no_time() {
    let used = |now: f64| json!({"elapsed_seconds": 45.0, "paused_at": now + 500.0});
    assert_eq!(runs_with(used).await, 2);
}

/// `start_time` is the clock of another process. It means nothing here.
#[tokio::test]
async fn a_start_time_of_another_process_does_not_count() {
    let used = |_| json!({"elapsed_seconds": 0.0, "start_time": 1.0e12});
    assert_eq!(runs_with(used).await, 3);
}

#[tokio::test]
async fn the_model_calls_before_a_pause_count() {
    let used = |_| json!({"elapsed_seconds": 0.0, "attempt_count": 4, "total_function_calls": 9});
    assert_eq!(runs_with(used).await, 1);
}
