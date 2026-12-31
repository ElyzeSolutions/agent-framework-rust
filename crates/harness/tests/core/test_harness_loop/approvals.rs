//! A loop ends when a person must answer.

use agent_framework_core::types::{AgentResponse, ChatResponse, Content, Message, Role};
use agent_framework_harness::looping::{AgentLoop, LoopRound};
use agent_framework_testkit::answer;

use super::{Seen, alone, looping};
use crate::talk::{approvals, empty_call};

/// A model that asks for an approval itself.
pub fn asks() -> ChatResponse {
    answer(vec![request()])
}

pub fn request() -> Content {
    Content::approval_request("call-1", empty_call("call-1", "write_file"))
}

fn is_waiting(contents: Vec<Content>) -> bool {
    let answer = AgentResponse {
        messages: vec![Message::new(Role::ASSISTANT, contents)],
        ..AgentResponse::default()
    };
    answer.user_input_requests().next().is_some()
}

#[test]
fn test_has_pending_approval_request_detects_request() {
    assert!(is_waiting(vec![request()]));
}

#[test]
fn test_has_pending_approval_request_false_for_plain_response() {
    assert!(!is_waiting(vec![Content::text("hi")]));
    assert!(!is_waiting(Vec::new()));
}

async fn check(is_streamed: bool) {
    let seen = Seen::default();
    let sees = seen.clone();
    let agent_loop = AgentLoop::new(move |round: &LoopRound| {
        sees.add(round.number);
        true
    });
    let talk = looping(agent_loop.max_rounds(5), &[]).streamed(is_streamed);
    talk.then(asks());
    let played = alone(&talk, "write a file").await;
    assert_eq!(talk.client.calls(), 1);
    assert_eq!(seen.all(), [0; 0]);
    assert_eq!(approvals(&played).len(), 1);
}

#[tokio::test]
async fn test_non_streaming_escape_hatch_stops_on_pending_approval() {
    check(false).await;
}

#[tokio::test]
async fn test_streaming_escape_hatch_stops_on_pending_approval() {
    check(true).await;
}
