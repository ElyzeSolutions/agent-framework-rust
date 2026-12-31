//! Ends a batch that must not go on.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use agent_framework_core::types::{ChatResponse, Content, Error, ErrorKind, Message};

use super::settlement::Input;
use crate::approvals::CallRef;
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
        let is_stop = self.is_stop(&error);
        let results = results_of(calls, is_stop);
        self.end_batch(response, results, !is_stop).await;
        error
    }

    /// The same for the calls of an earlier run. A history or the service has these calls, so only the results go into the record.
    ///
    /// Results that the caller gave, and that no request has carried, go to the service too: it refuses each request while one of its
    /// calls has no result.
    pub(crate) async fn abort_replay(&mut self, calls: Vec<Slot>, error: Error) -> Error {
        let is_stop = self.is_stop(&error);
        let (known, calls): (Vec<Slot>, Vec<Slot>) =
            calls.into_iter().partition(|slot| slot.is_known);
        let results = results_of(calls, is_stop);
        if let Err(problem) = self.record_replay(&results) {
            tracing::error!(error = %self.setup.log_text(&problem), "The results of tools could not go into the session.");
        }
        self.made.push(Arc::new(Message::tool(results.clone())));
        let known = known.into_iter().filter_map(|slot| slot.ended);
        let mut answered: Vec<Content> = known.flat_map(|ended| ended.contents).collect();
        answered.extend(results);
        let results = with_input(self.kept.results().cloned(), answered);
        self.settle_abort(results, !is_stop).await;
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
        self.settle_abort(results, sends).await;
    }

    async fn settle_abort(&mut self, results: Vec<Content>, sends: bool) {
        if sends {
            self.settle_results(results, Vec::new()).await;
        } else if self.service_conversation().is_some() {
            // A stop sends nothing more. The next run sends the results first.
            self.record_unsent(Input::default(), &results, Vec::new());
        }
    }

    fn is_stop(&self, error: &Error) -> bool {
        error.kind() == ErrorKind::Cancelled && self.setup.stop.is_stopped()
    }
}

/// The results in the order of the calls. Each call without a result gets a text that says what is known.
fn results_of(calls: Vec<Slot>, is_stop: bool) -> Vec<Content> {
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
    results
}

/// The results of the caller go first. A call never gets two results.
fn with_input(input: impl Iterator<Item = Content>, results: Vec<Content>) -> Vec<Content> {
    let mut answered: HashMap<Option<String>, HashSet<Option<String>>> = HashMap::new();
    for call in results.iter().map(CallRef::of) {
        answered.entry(call.call_id).or_default().insert(call.id);
    }
    let is_open = |content: &Content| {
        let call = CallRef::of(content);
        let ids = answered.get(&call.call_id);
        // A provider can use a `call_id` again. Only two different framework ids say that there are two calls.
        ids.is_none_or(|ids| call.id.is_some() && !ids.contains(&None) && !ids.contains(&call.id))
    };
    let mut all: Vec<Content> = input.filter(is_open).collect();
    all.extend(results);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A service refuses a second result for one call.
    #[test]
    fn a_result_of_the_run_wins_over_one_of_the_caller() {
        let result = |id: &str, text: &str| Content::function_result(id, text);
        let input = vec![result("1", "caller"), result("2", "caller")];
        let own = vec![result("2", "run"), result("3", "run")];
        let expected = [
            result("1", "caller"),
            result("2", "run"),
            result("3", "run"),
        ];
        assert_eq!(with_input(input.into_iter(), own), expected);
    }
}
