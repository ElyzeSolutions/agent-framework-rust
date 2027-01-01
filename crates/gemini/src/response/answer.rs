//! A whole answer, or one event, becomes a response or an update.

use std::sync::Arc;

use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Content, FinishReason, MergeMode, Message, Raw, Result, Role,
    UsageDetails,
};
use agent_framework_core::{confirm_answer, confirm_end, is_local_call};
use serde_json::Value;

use super::parts::Parts;
use super::{GeminiAnswer, candidate, text};
use crate::signatures::Signatures;

const COUNTS: [(&str, &str); 5] = [
    ("promptTokenCount", UsageDetails::INPUT),
    ("candidatesTokenCount", UsageDetails::OUTPUT),
    ("totalTokenCount", UsageDetails::TOTAL),
    ("cachedContentTokenCount", UsageDetails::CACHE_READ),
    ("thoughtsTokenCount", UsageDetails::REASONING),
];

/// The model wrote a call that cannot be read, or a call of a tool that the request does not have.
const BROKEN_CALL: [&str; 2] = ["MALFORMED_FUNCTION_CALL", "UNEXPECTED_TOOL_CALL"];

/// Reads the answers to one request.
pub(crate) struct Reader<'a> {
    pub(crate) signatures: &'a Signatures,
    /// The last version of the model that the service named, or else the model of the request.
    pub(crate) model: String,
}

impl Reader<'_> {
    pub(crate) fn whole(&mut self, answer: Value) -> ChatResponse {
        let message = Message::new(Role::ASSISTANT, self.contents(&answer, false));
        ChatResponse {
            usage_details: usage(&answer),
            model: Some(self.model_of(&answer)),
            finish_reason: finish_reason(&answer),
            raw: Raw::new(GeminiAnswer(Arc::new(answer))),
            ..ChatResponse::new(vec![message])
        }
    }

    pub(crate) fn update(&mut self, event: Value) -> ChatResponseUpdate {
        let mut contents = self.contents(&event, true);
        let finish_reason = finish_reason(&event);
        // The counts of an event before the last one are not complete.
        if finish_reason.is_some()
            && let Some(usage) = usage(&event)
        {
            contents.push(Content::usage(usage).with_merge_mode(MergeMode::Replace));
        }
        ChatResponseUpdate {
            role: Some(Role::ASSISTANT),
            model: Some(self.model_of(&event)),
            finish_reason,
            raw: Raw::new(GeminiAnswer(Arc::new(event))),
            ..ChatResponseUpdate::new(contents)
        }
    }

    fn contents(&self, answer: &Value, streamed: bool) -> Vec<Content> {
        let parts = candidate(answer).and_then(|it| it.get("content")?.get("parts")?.as_array());
        let reader = Parts {
            signatures: self.signatures,
            streamed,
        };
        let mut contents = Vec::new();
        for part in parts.into_iter().flatten() {
            reader.read(part, &mut contents);
        }
        contents
    }

    fn model_of(&mut self, answer: &Value) -> String {
        if let Some(version) = text(answer, "modelVersion") {
            version.clone_into(&mut self.model);
        }
        self.model.clone()
    }
}

fn usage(answer: &Value) -> Option<UsageDetails> {
    let counts = answer.get("usageMetadata")?;
    let count = |(name, ours)| Some((ours, counts.get(name)?.as_i64()?));
    let found: Vec<_> = COUNTS.into_iter().filter_map(count).collect();
    (!found.is_empty()).then(|| found.into_iter().collect())
}

/// An update with only the counts of this event.
pub(super) fn late_usage(event: &Value) -> Option<ChatResponseUpdate> {
    let usage = Content::usage(usage(event)?).with_merge_mode(MergeMode::Replace);
    Some(ChatResponseUpdate {
        role: Some(Role::ASSISTANT),
        ..ChatResponseUpdate::new(vec![usage])
    })
}

/// Gives the answer back when its end lets its calls run.
pub(crate) fn confirmed(response: ChatResponse, is_complete: bool) -> Result<ChatResponse> {
    let mut contents = response.messages.iter().flat_map(|it| &it.contents);
    if contents.any(is_local_call) {
        // The framework has the reason `tool_calls` for a call that Gemini could not read. It must not run.
        let reasons = response.raw.all::<GeminiAnswer>();
        let mut reasons = reasons.filter_map(|answer| reason(&answer.0));
        if let Some(broken) = reasons.find(|reason| BROKEN_CALL.contains(reason)) {
            confirm_end(Some(&broken.to_owned().into()), is_complete)?;
        }
    }
    confirm_answer(response, is_complete)
}

fn reason(answer: &Value) -> Option<&str> {
    text(candidate(answer)?, "finishReason")
}

/// Why the answer ended. `None` when it goes on.
fn finish_reason(answer: &Value) -> Option<FinishReason> {
    let Some(reason) = reason(answer) else {
        // Gemini blocked the request itself.
        let blocked = answer.get("promptFeedback")?;
        return text(blocked, "blockReason").map(|_| FinishReason::CONTENT_FILTER);
    };
    Some(match reason {
        "FINISH_REASON_UNSPECIFIED" => return None,
        "STOP" => FinishReason::STOP,
        "MAX_TOKENS" => FinishReason::LENGTH,
        "SAFETY"
        | "RECITATION"
        | "LANGUAGE"
        | "BLOCKLIST"
        | "PROHIBITED_CONTENT"
        | "SPII"
        | "IMAGE_SAFETY"
        | "IMAGE_PROHIBITED_CONTENT"
        | "IMAGE_RECITATION" => FinishReason::CONTENT_FILTER,
        _ if BROKEN_CALL.contains(&reason) => FinishReason::TOOL_CALLS,
        // The name is worth more than nothing: it says that the answer did not end as usual.
        other => other.to_owned().into(),
    })
}
