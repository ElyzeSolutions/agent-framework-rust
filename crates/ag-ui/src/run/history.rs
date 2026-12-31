//! Which messages a run gets, and what the snapshot needs besides them.

use std::collections::BTreeSet;

use agent_framework_core::types::{JsonMap, Result};

use crate::json::is_filled;
use crate::messages::Sourced;
use crate::snapshots::{ThreadSnapshot, extend_history, question_id};

/// The messages of one request.
#[derive(Debug, Default)]
pub(super) struct Turn {
    /// The messages for the agent.
    pub(super) messages: Vec<Sourced<JsonMap>>,
    /// The whole conversation, when the model service has the start of it and `messages` is only the end.
    pub(super) whole: Option<Vec<JsonMap>>,
    /// Stored messages before `messages` that the agent does not get.
    pub(super) before: Vec<JsonMap>,
}

/// How a request goes on with a stored conversation.
#[derive(Debug, Clone, Copy)]
pub(super) struct Kind {
    /// The client answers a question.
    pub(super) is_resume: bool,
    /// One of the stored questions is an approval of a call.
    pub(super) has_approvals: bool,
    /// The model service keeps the conversation.
    pub(super) has_service: bool,
}

impl Turn {
    /// Only the messages of the client count as new, and only what is stored counts as history.
    pub(super) fn of(
        sent: Vec<JsonMap>,
        stored: Option<&ThreadSnapshot>,
        kind: Kind,
    ) -> Result<Self> {
        let Some(stored) = stored else {
            return Ok(Self {
                messages: sent.into_iter().map(Sourced::sent).collect(),
                ..Self::default()
            });
        };
        let history = stored.messages.clone();
        if sent.is_empty() && !kind.has_service && kind.is_resume && !kind.has_approvals {
            // The answer alone is the input. The model does not need the conversation to say "done".
            return Ok(Self {
                before: history,
                ..Self::default()
            });
        }
        let length = history.len();
        let mut messages = if sent.is_empty() && (kind.has_service || kind.is_resume) {
            history.into_iter().map(Sourced::stored).collect()
        } else {
            let interrupts = stored.interrupt.as_deref().unwrap_or_default();
            extend_history(history, sent, interrupts)?
        };
        if !kind.has_service {
            return Ok(Self {
                messages,
                ..Self::default()
            });
        }
        let whole = messages.iter().map(|read| read.message.clone()).collect();
        messages.drain(..length.min(messages.len()));
        Ok(Self {
            messages,
            whole: Some(whole),
            before: Vec::new(),
        })
    }

    /// Adds a message that the server made of an answer.
    pub(super) fn add(&mut self, message: JsonMap) {
        if let Some(whole) = &mut self.whole {
            whole.push(message.clone());
        }
        self.messages.push(Sourced::sent(message));
    }
}

/// The ids of the stored questions that ask for the approval of a call. The server must know each of them.
pub(super) fn approval_questions(stored: Option<&ThreadSnapshot>) -> BTreeSet<String> {
    let interrupts = stored.and_then(|it| it.interrupt.as_deref());
    let is_approval = |interrupt: &&JsonMap| {
        let about = interrupt
            .get("metadata")
            .and_then(|metadata| metadata.get("agent_framework"));
        let field = |name: &str| about.and_then(|about| about.get(name));
        field("type").is_some_and(|kind| kind == "function_approval_request")
            && !field("confirmation_tool_call_id").is_some_and(is_filled)
    };
    let interrupts = interrupts.unwrap_or_default().iter();
    interrupts
        .filter(is_approval)
        .filter_map(question_id)
        .collect()
}
