//! Tests of Microsoft for .NET. Each one keeps its name in snake case.
#![cfg(test)]

mod anonymous_delegating_ai_agent_tests;
mod chat_client_agent_approval_retry_tests;
mod chat_client_agent_chat_history_management_tests;
mod chat_client_agent_partial_persistence_on_cancellation_tests;
mod function_invocation_delegating_agent_tests;
mod function_invoking_chat_client_approvals_tests;
mod function_invoking_chat_client_tests;
mod invocable_function_bypassing_chat_client_tests;
mod message_injecting_chat_client_tests;
mod per_service_call_chat_history_persisting_chat_client_tests;

use agent_framework_core::types::{Content, Message, Role};
use agent_framework_testkit::{Played, contents};

/// The answers of a person to all requests in these messages, in one message.
fn answers_to(messages: &[Message], is_yes: bool) -> Message {
    let requests = contents(messages).into_iter();
    let answers = requests.filter_map(|content| content.to_approval_response(is_yes).ok());
    Message::new(Role::USER, answers.collect::<Vec<Content>>())
}

/// A yes to all requests of a run.
fn approve(paused: &Played) -> Message {
    answers_to(&paused.response().messages, true)
}
