//! The place where another provider adds what it does differently.

use std::fmt::Debug;

use agent_framework_core::types::{ChatResponse, ChatResponseUpdate, Content, Result};
use serde_json::Value;

use super::json::RawJson;

/// Changes how an answer is read.
///
/// A service with the same API can send more item types or more fields. Each method gets what the service sent, and the result of
/// this crate when it is complete. All methods do nothing by default.
pub trait AnswerHook: Debug + Send + Sync {
    /// Contents for an output item that this crate does not know. A stream calls this when the item ends.
    ///
    /// Without any content, the item stays in the answer as an unknown content.
    fn unknown_item(&self, _item: &Value) -> Vec<Content> {
        Vec::new()
    }

    /// Changes the update of one event before a reader gets it.
    ///
    /// # Errors
    ///
    /// An error ends the stream.
    fn update(&self, _event: &RawJson, _update: &mut ChatResponseUpdate) -> Result<()> {
        Ok(())
    }

    /// Changes a whole answer. A stream does not call this.
    ///
    /// # Errors
    ///
    /// The answer is not usable.
    fn answer(&self, _body: &RawJson, _answer: &mut ChatResponse) -> Result<()> {
        Ok(())
    }
}
