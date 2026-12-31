//! Ends a batch that must not go on.

use std::sync::Arc;

use agent_framework_core::types::{ChatResponse, Content, Error, ErrorKind, Message};

use crate::batch::Slot;
use crate::batch::result::{self, NoResult};
use crate::run::Run;

impl Run {
    /// A middleware, the observer or a stop ended the batch. Finished results stay, and each other call gets a text that says what
    /// is known. A stop sends nothing to the service.
    pub(crate) async fn abort(
        &mut self,
        response: ChatResponse,
        calls: Vec<Slot>,
        error: Error,
    ) -> Error {
        let is_stop = error.kind() == ErrorKind::Cancelled && self.setup.stop.is_stopped();
        let mut results = Vec::with_capacity(calls.len());
        for slot in calls {
            let reason = match (is_stop, slot.is_uncertain) {
                (_, true) => NoResult::Uncertain,
                (true, false) => NoResult::NotStarted,
                (false, false) => NoResult::Aborted,
            };
            let contents = slot.ended.map_or_default(|ended| ended.contents);
            let before = results.len();
            let is_result = |content: &Content| content.as_function_result().is_some();
            results.extend(contents.into_iter().filter(is_result));
            if results.len() == before {
                results.push(result::none(&slot.call, reason));
            }
        }
        self.end_batch(response, results, !is_stop).await;
        error
    }

    /// The batch has an unknown name, so no call of it ran.
    pub(crate) async fn abort_unknown(
        &mut self,
        response: ChatResponse,
        calls: Vec<Content>,
        error: Error,
    ) -> Error {
        let reason = NoResult::Unknown(error.message());
        let results = calls.iter().map(|call| result::none(call, reason));
        self.end_batch(response, results.collect(), true).await;
        error
    }

    async fn end_batch(&mut self, response: ChatResponse, results: Vec<Content>, sends: bool) {
        let mut messages = response.messages;
        messages.push(Message::tool(results.clone()));
        self.record_abort(&messages);
        self.made.extend(messages.into_iter().map(Arc::new));
        if sends {
            self.settle_results(results).await;
        }
    }
}
