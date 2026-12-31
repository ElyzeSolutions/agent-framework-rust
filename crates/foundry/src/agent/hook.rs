//! What an agent of the service sends and a model does not.

use agent_framework_core::types::{ChatResponse, ChatResponseUpdate, Content, JsonMap, Result};
use agent_framework_openai::response::{AnswerHook, RawJson};
use serde::Deserialize;
use serde_json::Value;

use super::HOSTED_SESSION;
use crate::chat::FoundryHook;

/// Reads one answer of an agent: the consents, and the handle of a hosted agent.
#[derive(Debug)]
pub(super) struct AgentHook(FoundryHook);

impl Default for AgentHook {
    fn default() -> Self {
        Self(FoundryHook::without_reasoning())
    }
}

#[derive(Deserialize)]
struct Handle {
    #[serde(default)]
    agent_session_id: Value,
}

#[derive(Deserialize)]
struct Event {
    response: Option<Handle>,
}

impl Handle {
    fn write(self, properties: &mut JsonMap) {
        properties.insert(HOSTED_SESSION.to_owned(), self.agent_session_id);
    }

    fn is_set(&self) -> bool {
        let id = self.agent_session_id.as_str();
        id.is_some_and(|id| !id.is_empty())
    }
}

impl AnswerHook for AgentHook {
    fn unknown_item(&self, item: &Value) -> Vec<Content> {
        self.0.unknown_item(item)
    }

    fn update(&self, event: &RawJson, update: &mut ChatResponseUpdate) -> Result<()> {
        self.0.update(event, update)?;
        let handle = event.read::<Event>().ok().and_then(|event| event.response);
        if let Some(handle) = handle.filter(Handle::is_set) {
            handle.write(update.additional_properties.get_or_insert_default());
        }
        Ok(())
    }

    fn answer(&self, body: &RawJson, answer: &mut ChatResponse) -> Result<()> {
        self.0.answer(body, answer)?;
        let handle = body.read::<Handle>().ok();
        if let Some(handle) = handle.filter(Handle::is_set) {
            handle.write(&mut answer.additional_properties);
        }
        Ok(())
    }
}
