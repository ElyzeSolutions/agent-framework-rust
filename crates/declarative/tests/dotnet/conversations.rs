//! Conversations of a workflow: make one, add, copy and read messages.

use std::collections::BTreeSet;

use serde_json::Value as Json;

use crate::support::flow::Ran;

/// The ids of all conversations next to the one of the workflow.
pub fn made(ran: &Ran) -> BTreeSet<String> {
    let own = ran
        .get("System.ConversationId")
        .as_str()
        .unwrap()
        .to_owned();
    let all = ran.get("System.conversations").as_object().unwrap().keys();
    all.filter(|id| **id != own).cloned().collect()
}

/// Role and text of the messages.
pub fn said(messages: &Json) -> Vec<(&str, &str)> {
    let messages = messages.as_array().unwrap().iter();
    messages
        .map(|one| (one["role"].as_str().unwrap(), one["text"].as_str().unwrap()))
        .collect()
}
