//! What Foundry sends and OpenAI does not.

use std::collections::HashSet;
use std::fmt;
use std::sync::{Mutex, PoisonError};

use agent_framework_core::types::{ChatResponse, ChatResponseUpdate, Content, Result};
use agent_framework_openai::response::{AnswerHook, RawJson};
use serde::Deserialize;
use serde_json::Value;

use super::reasoning;
use crate::consent;

/// Reads one answer of Foundry.
#[derive(Default)]
pub(crate) struct FoundryHook {
    /// An agent of the service keeps its reasoning itself, so no request gives it back.
    leaves_reasoning: bool,
    /// The requests for a consent that are out already, by their id. A stream can say the same one three times.
    seen: Mutex<HashSet<String>>,
}

/// The links are not shown.
impl fmt::Debug for FoundryHook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FoundryHook")
    }
}

/// The part of an event that says whether it is of interest.
#[derive(Deserialize)]
struct Head {
    #[serde(rename = "type", default)]
    kind: Value,
}

#[derive(Deserialize)]
struct WithItem {
    #[serde(default)]
    item: Value,
}

#[derive(Deserialize)]
struct WithOutput {
    #[serde(default)]
    output: Value,
}

fn kind(item: &Value) -> Option<&str> {
    item.get("type").and_then(Value::as_str)
}

impl FoundryHook {
    /// For answers whose reasoning never goes back.
    pub(crate) fn without_reasoning() -> Self {
        Self {
            leaves_reasoning: true,
            ..Self::default()
        }
    }

    /// The content for a request that is not out yet.
    fn consent(&self, source: &Value) -> Option<Content> {
        let content = consent::content(source)?;
        let mut keys = ["id", "consent_link"].into_iter();
        let key = keys.find_map(|key| source.get(key)?.as_str().filter(|it| !it.is_empty()))?;
        // A panic elsewhere cannot leave half of an entry in the set.
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        seen.insert(key.to_owned()).then_some(content)
    }
}

impl AnswerHook for FoundryHook {
    fn unknown_item(&self, item: &Value) -> Vec<Content> {
        if kind(item) != Some(consent::ITEM) {
            return Vec::new();
        }
        self.consent(item).into_iter().collect()
    }

    fn update(&self, event: &RawJson, update: &mut ChatResponseUpdate) -> Result<()> {
        // The parser read the event already. What it accepted and this cannot read has nothing for Foundry.
        let Ok(head) = event.read::<Head>() else {
            return Ok(());
        };
        let item = || event.read::<WithItem>().map(|event| event.item).ok();
        match head.kind.as_str() {
            Some(consent::EVENT) => {
                let event = event.read::<Value>().ok();
                let content = event.and_then(|event| self.consent(&event));
                update.contents.extend(content);
            }
            // The person must sign in before the answer can go on, so this does not wait for the end of the item.
            Some("response.output_item.added") => {
                let item = item().filter(|item| kind(item) == Some(consent::ITEM));
                let content = item.and_then(|item| self.consent(&item));
                update.contents.extend(content);
            }
            Some("response.output_item.done") if !self.leaves_reasoning => {
                if let Some(item) = item() {
                    reasoning::keep_one(&item, &mut update.contents);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn answer(&self, body: &RawJson, answer: &mut ChatResponse) -> Result<()> {
        if !self.leaves_reasoning
            && let Ok(WithOutput { output }) = body.read()
            && let Value::Array(items) = output
        {
            reasoning::keep(&items, &mut answer.messages);
        }
        Ok(())
    }
}
