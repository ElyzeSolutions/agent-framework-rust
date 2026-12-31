//! The messages that the loop writes.

use agent_framework_core::MiddlewareSet;
use agent_framework_core::types::{AgentResponseUpdate, Content, Message, Role};
use agent_framework_harness::looping::{AgentLoop, Decision, LoopRound};
use agent_framework_testkit::{Reply, update};

use super::{last_message, once, talk, texts};
use crate::talk::Talk;

fn named(text: &str, author: &str) -> Message {
    let mut message = Message::user(text);
    message.author_name = Some(author.to_owned());
    message
}

/// Goes on one time with a message that has its own author.
fn explicit(round: &LoopRound) -> Decision {
    if round.number > 1 {
        return Decision::stop();
    }
    Decision::go_on().with_input(named("explicit", "evaluator"))
}

#[tokio::test]
async fn run_async_aggregates_on_behalf_of_feedback_and_responses_async() {
    let talk = talk(AgentLoop::new(once("fix it")).input_author("loop"));
    talk.says("ack").says("ack");
    let played = talk.run("original").await;
    assert_eq!(texts(&played), ["ack", "fix it", "ack"]);
    let written = &played.response().messages[1];
    assert_eq!(written.role, Role::USER);
    assert_eq!(written.author_name.as_deref(), Some("loop"));
    assert_eq!(last_message(&talk).author_name.as_deref(), Some("loop"));
}

#[tokio::test]
async fn run_async_continue_with_messages_are_surfaced_without_author_name_override_async() {
    let talk = talk(AgentLoop::new(explicit).input_author("loop"));
    talk.says("ack").says("ack");
    let played = talk.run("original").await;
    assert_eq!(texts(&played), ["ack", "explicit", "ack"]);
    let written = &played.response().messages[1];
    assert_eq!(written.author_name.as_deref(), Some("evaluator"));
}

#[tokio::test]
async fn run_async_exclude_on_behalf_of_messages_omits_them_from_response_async() {
    let talk = talk(AgentLoop::new(once("fix it")).hide_input());
    talk.says("ack").says("ack");
    assert_eq!(texts(&talk.run("original").await), ["ack", "ack"]);
    assert_eq!(last_message(&talk).text(), "fix it");
}

/// The first input goes to the agent again, but the caller wrote it, so the answer does not have it.
#[tokio::test]
async fn run_async_fresh_context_surfaces_only_aggregated_feedback_async() {
    let talk = talk(AgentLoop::new(once("fix it")).fresh_context());
    talk.says("ack").says("ack");
    let played = talk.run("original").await;
    assert_eq!(texts(&played), ["ack", "fix it", "ack"]);
    let sent = talk.last_request();
    let sent: Vec<_> = sent.iter().map(Message::text).collect();
    assert_eq!(sent, ["original", "fix it"]);
}

/// A note is for the model one time. A round without a note does not send the last one again.
#[tokio::test]
async fn run_async_non_fresh_latest_empty_does_not_reinject_stale_feedback_async() {
    let agent_loop = AgentLoop::new(|round: &LoopRound| round.number < 3)
        .progress(|round| (round.number == 1).then(|| "only note".to_owned()));
    let middleware = MiddlewareSet::new().with_agent(agent_loop);
    let talk = Talk::build(|agent| agent.middleware(middleware));
    talk.goes("go").await;
    let sent = talk.last_request();
    let notes = sent
        .iter()
        .filter(|message| message.text().contains("only note"));
    assert_eq!(notes.count(), 1);
}

/// An answer of a service with ids.
fn with_ids(number: u32) -> Reply {
    let mut update = update(vec![Content::text("ack")]);
    update.response_id = Some(format!("resp-{number}"));
    vec![update].into()
}

fn text(update: &AgentResponseUpdate) -> String {
    let contents = update.contents.iter();
    contents.filter_map(Content::as_text).collect()
}

/// Two rounds of a stream. The second value is the message that the loop wrote.
async fn stream(talk: Talk, second: Reply) -> (Vec<String>, AgentResponseUpdate) {
    let talk = talk.streamed(true);
    talk.then(with_ids(1)).then(second);
    let played = talk.run("original").await;
    let _ = played.response();
    let texts = played.updates.iter().map(text).collect();
    (texts, played.updates[1].clone())
}

#[tokio::test]
async fn run_streaming_async_surfaces_on_behalf_of_feedback_before_reinvocation_async() {
    let talk = talk(AgentLoop::new(once("fix it")).input_author("loop"));
    let (texts, written) = stream(talk, with_ids(2)).await;
    assert_eq!(texts, ["ack", "fix it", "ack"]);
    assert_eq!(written.role, Some(Role::USER));
    assert_eq!(written.author_name.as_deref(), Some("loop"));
    assert_eq!(written.response_id.as_deref(), Some("resp-2"));
    assert_eq!(written.agent_id, None);
    assert!(written.message_id.is_some_and(|id| !id.is_empty()));
}

#[tokio::test]
async fn run_streaming_async_exclude_on_behalf_of_messages_omits_them_from_updates_async() {
    let talk = talk(AgentLoop::new(once("fix it")).hide_input());
    let client = talk.client.clone();
    let (texts, _) = stream(talk, with_ids(2)).await;
    assert_eq!(texts, ["ack", "ack"]);
    let requests = client.requests();
    let last = requests[1].messages.entries().last().unwrap();
    assert_eq!(last.message.text(), "fix it");
}

#[tokio::test]
async fn run_streaming_async_continue_with_messages_gets_generated_message_id_and_inherits_ids_async()
 {
    let (texts, written) = stream(talk(AgentLoop::new(explicit)), with_ids(2)).await;
    assert_eq!(texts, ["ack", "explicit", "ack"]);
    assert_eq!(written.author_name.as_deref(), Some("evaluator"));
    assert_eq!(written.response_id.as_deref(), Some("resp-2"));
    assert_eq!(written.agent_id, None);
    assert!(written.message_id.is_some_and(|id| !id.is_empty()));
}

#[tokio::test]
async fn run_streaming_async_no_inner_updates_generates_response_id_for_on_behalf_of_async() {
    let talk = talk(AgentLoop::new(once("fix it")).input_author("loop"));
    let (texts, written) = stream(talk, Reply::Updates(Vec::new())).await;
    // The end of the answer can come as an update without a part.
    assert_eq!(texts.concat(), "ackfix it");
    assert_eq!(written.author_name.as_deref(), Some("loop"));
    assert!(written.response_id.is_some_and(|id| !id.is_empty()));
    assert!(written.message_id.is_some_and(|id| !id.is_empty()));
}
