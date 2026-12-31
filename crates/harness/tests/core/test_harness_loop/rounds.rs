//! How many rounds there are, and what a round gets.

use agent_framework_harness::looping::{AgentLoop, GO_ON, LoopRound, ask};

use super::{COMPLETE, Seen, always, asked, goes, has, is_open, looping, texts};

#[tokio::test]
async fn test_loop_stops_at_max_iterations() {
    let talk = looping(AgentLoop::new(always).max_rounds(3), &[]);
    goes(&talk, "start").await;
    assert_eq!(talk.client.calls(), 3);
}

#[tokio::test]
async fn test_should_continue_controls_iterations_and_receives_kwargs() {
    let seen = Seen::default();
    let sees = seen.clone();
    let agent_loop = AgentLoop::new(move |round: &LoopRound| {
        let (answer, first) = (round.answer.text(), texts(&round.original_input));
        sees.add((round.number, answer, first));
        round.number < 2
    });
    let talk = looping(agent_loop, &["one", "two"]);
    goes(&talk, "start").await;
    assert_eq!(talk.client.calls(), 2);
    let start = || vec!["start".to_owned()];
    let expected = [
        (1, "one".to_owned(), start()),
        (2, "two".to_owned(), start()),
    ];
    assert_eq!(seen.all(), expected);
}

#[tokio::test]
async fn test_async_should_continue_is_awaited() {
    let seen = Seen::default();
    let sees = seen.clone();
    let agent_loop = AgentLoop::new(ask(move |round: LoopRound| {
        let sees = sees.clone();
        async move {
            tokio::task::yield_now().await;
            sees.add(round.number);
            round.number < 3
        }
    }));
    let talk = looping(agent_loop, &[]);
    goes(&talk, "start").await;
    assert_eq!(talk.client.calls(), 3);
    assert_eq!(seen.all(), [1, 2, 3]);
}

#[tokio::test]
async fn test_default_next_message_nudge_is_used() {
    let talk = looping(AgentLoop::new(always).max_rounds(2), &[]);
    goes(&talk, "original task").await;
    assert_eq!(asked(&talk.client, 0), ["original task"]);
    assert!(asked(&talk.client, 1).contains(&GO_ON.to_owned()));
}

#[tokio::test]
async fn test_custom_next_message_callable() {
    let agent_loop = AgentLoop::new(always)
        .max_rounds(2)
        .next_input(|round| Some(format!("iteration {} follow-up", round.number)));
    let talk = looping(agent_loop, &[]);
    goes(&talk, "original task").await;
    assert!(has(&asked(&talk.client, 1), "iteration 1 follow-up"));
}

#[tokio::test]
async fn test_next_message_returning_none_reuses_messages() {
    let agent_loop = AgentLoop::new(always)
        .max_rounds(2)
        .next_input(|_| None::<String>);
    let talk = looping(agent_loop, &[]);
    goes(&talk, "only message").await;
    assert_eq!(asked(&talk.client, 1), ["only message"]);
}

#[tokio::test]
async fn test_should_continue_marker_stops_loop_early() {
    let answer = format!("working {COMPLETE}");
    let talk = looping(AgentLoop::new(is_open).max_rounds(10), &[&answer]);
    goes(&talk, "task").await;
    assert_eq!(talk.client.calls(), 1);
}

#[tokio::test]
async fn test_should_continue_callable_stops_loop_early() {
    let agent_loop = AgentLoop::new(|round: &LoopRound| round.number < 2).max_rounds(10);
    let talk = looping(agent_loop, &[]);
    goes(&talk, "task").await;
    assert_eq!(talk.client.calls(), 2);
}

#[tokio::test]
async fn test_additional_instructions_injected_as_system_message() {
    let agent_loop = AgentLoop::new(always)
        .max_rounds(2)
        .fresh_context()
        .instructions("Be terse.");
    let talk = looping(agent_loop, &[]);
    goes(&talk, "hello").await;
    for request in [0, 1] {
        assert!(asked(&talk.client, request).contains(&"Be terse.".to_owned()));
    }
}
