//! Behavior of the servers that neither Python nor .NET tests.
#![cfg(test)]

mod approvals;
mod chat_completions;
mod chat_messages;
mod conversations;
#[path = "../common/site.rs"]
#[expect(dead_code, reason = "other tests use more of it")]
mod site;
