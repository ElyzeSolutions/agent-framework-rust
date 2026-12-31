//! Several conditions.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_harness::looping::{AgentLoop, Decision, LoopCondition, LoopRound};

use super::{last_message, once, talk};

/// Says stop, and counts how often it is asked.
fn counting(count: &Arc<AtomicUsize>) -> impl LoopCondition + 'static {
    let count = Arc::clone(count);
    move |_: &LoopRound| {
        count.fetch_add(1, Ordering::SeqCst);
        false
    }
}

#[tokio::test]
async fn run_async_multiple_evaluators_first_reinvoke_wins_and_short_circuits_async() {
    let second = Arc::new(AtomicUsize::new(0));
    let talk = talk(AgentLoop::new(once("from first")).or_while(counting(&second)));
    talk.goes("go").await;
    assert_eq!(talk.client.calls(), 2);
    assert_eq!(last_message(&talk).text(), "from first");
    assert_eq!(second.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn run_async_multiple_evaluators_later_evaluator_can_continue_async() {
    let stops = AgentLoop::new(|_: &LoopRound| false);
    let talk = talk(stops.or_while(once("from second")));
    talk.goes("go").await;
    assert_eq!(talk.client.calls(), 2);
    assert_eq!(last_message(&talk).text(), "from second");
}

#[tokio::test]
async fn run_async_multiple_evaluators_all_stop_stops_async() {
    let stops = AgentLoop::new(|_: &LoopRound| false);
    let talk = talk(stops.or_while(|_: &LoopRound| false));
    talk.goes("go").await;
    assert_eq!(talk.client.calls(), 1);
}

/// All conditions see the same notes.
#[tokio::test]
async fn run_async_feedback_log_is_shared_across_evaluators_async() {
    let seen = Arc::new(AtomicUsize::new(0));
    let sees = Arc::clone(&seen);
    let agent_loop = AgentLoop::new(|round: &LoopRound| {
        let decision = Decision::from(round.number < 3);
        decision.with_feedback(format!("fb {}", round.number))
    })
    .or_while(move |round: &LoopRound| {
        sees.fetch_add(round.progress.len(), Ordering::SeqCst);
        assert_eq!(round.progress, ["fb 1", "fb 2"]);
        false
    })
    .progress(|round| round.feedback.clone())
    .max_rounds(5);
    let talk = talk(agent_loop);
    talk.goes("go").await;
    assert_eq!(talk.client.calls(), 3);
    assert_eq!(seen.load(Ordering::SeqCst), 2);
}
