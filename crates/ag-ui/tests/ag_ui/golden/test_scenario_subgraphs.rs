//! The whole streams of the travel planner.

use crate::support::travel::{planner, ritz, united};
use crate::support::workflow::{answers, run};
use crate::support::*;

async fn first_turn(thread: &str, words: &str) -> Value {
    run(&planner(), &user_in(thread, words)).await
}

fn agent_of(interrupt: &Value) -> Value {
    interrupt["metadata"]["agent_framework"]["value"]["agent"].clone()
}

#[tokio::test]
async fn test_subgraphs_turn1_golden_bookends() {
    bookends(&first_turn("thread-sub-golden-1", "Plan a trip to San Francisco").await);
}

#[tokio::test]
async fn test_subgraphs_turn1_no_errors() {
    no_error(&first_turn("thread-sub-golden-2", "Plan a trip").await);
}

#[tokio::test]
async fn test_subgraphs_turn1_has_step_events() {
    let events = first_turn("thread-sub-golden-3", "Plan a trip").await;
    has_type(&events, "STEP_STARTED");
    has_type(&events, "STEP_FINISHED");
}

#[tokio::test]
async fn test_subgraphs_turn1_interrupt_structure() {
    let events = first_turn("thread-sub-golden-4", "Plan a trip to SF").await;
    let interrupt = &interrupts_in(&events)[0];
    assert_eq!(agent_of(interrupt), "flights");
    let options = &interrupt["metadata"]["agent_framework"]["value"]["options"];
    assert_eq!(len(options), 2);
}

#[tokio::test]
async fn test_subgraphs_turn1_text_messages_balanced() {
    texts_balanced(&first_turn("thread-sub-golden-5", "Plan a trip").await);
}

#[tokio::test]
async fn test_subgraphs_turn1_ordered_flow() {
    in_order(
        &first_turn("thread-sub-golden-6", "Plan a trip").await,
        &[
            "RUN_STARTED",
            "STATE_SNAPSHOT",
            "STEP_STARTED",
            "RUN_FINISHED",
        ],
    );
}

#[tokio::test]
async fn test_subgraphs_full_flow_event_ordering() {
    let planner = planner();
    let thread = json!({"thread_id": "thread-sub-golden-full"});
    let first = joined(&[user("Plan a trip to SF from Amsterdam"), thread.clone()]);
    let events = run(&planner, &first).await;
    sound(&events);
    let flight = interrupts_in(&events)[0]["id"].clone();

    // A screen can send the choice as text.
    let choice = answers(&flight, &json!(dumps(&united())));
    let events = run(&planner, &joined(&[choice, thread.clone()])).await;
    sound(&events);
    let interrupt = interrupts_in(&events)[0].clone();
    assert_eq!(agent_of(&interrupt), "hotels");

    let choice = answers(&interrupt["id"], &json!(dumps(&ritz())));
    let events = run(&planner, &joined(&[choice, thread])).await;
    sound(&events);
    is_over(&events);
}
