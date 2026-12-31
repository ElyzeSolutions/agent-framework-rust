//! Requests that only give results to a conversation that the service keeps.
//!
//! The service has the calls. It refuses each later request until each call has a result.

use std::collections::HashSet;

use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Content, ContentKind, Error, ErrorKind, Message, Result,
};
use agent_framework_core::{CallPurpose, ChatOptions, Delivery, ToolChoice};
use serde_json::Value;

use super::LOCAL_HISTORY_CONVERSATION;
use super::settlement::Input;
use crate::approvals::Held;
use crate::contents::{is_hosted_approval, is_result};
use crate::model::{Answer, Ask};
use crate::run::Run;

impl Run {
    /// A model call failed. The results that it carried go to the service in a request of their own.
    ///
    /// When the input has results of the caller, no request goes out: the caller can send its results again, and a request without them
    /// would leave their calls open. Then the session keeps the results of this run.
    pub(crate) async fn settle_after_failure(&mut self) {
        let results = std::mem::take(&mut self.fresh_results);
        let late = self.take_late();
        if self.kept.has_caller_results {
            let is_recorded = self.setup.keeps_record();
            if !results.is_empty() && !is_recorded && self.service_conversation().is_some() {
                self.record_unsent(self.kept_input(), &results, late);
            }
            return;
        }
        self.settle_results(results, late).await;
    }

    /// Sends results, and does its best: the first error of the run is the one that the caller gets.
    ///
    /// `late` came after the results, in the request that failed. Its source has forgotten it, so it goes to the service too.
    pub(super) async fn settle_results(&mut self, results: Vec<Content>, late: Vec<Message>) {
        if results.is_empty() || self.service_conversation().is_none() {
            return;
        }
        let mut messages = vec![Message::tool(results.clone())];
        messages.extend_from_slice(&late);
        match self
            .send_settlement(messages, self.settlement_options())
            .await
        {
            Ok(Answer { response, ended }) => {
                self.close_record(true);
                self.follow_service(&response);
                if self.end_call(ended).await.is_err() {
                    tracing::warn!(
                        "A run that has another error already has an error at the end of its settlement too."
                    );
                }
            }
            Err(error) if self.keep_accepted(&error) => {
                tracing::warn!(
                    "The service took the results of the tools, but no history has them."
                );
            }
            Err(error) => {
                self.record_unsent(Input::default(), &results, late);
                let kind = error.kind();
                let text = format!(
                    "Failed to settle dangling function calls on the service-managed conversation ({kind:?}); the next request over this conversation may be rejected by the service."
                );
                if self.setup.config.logs_private_data {
                    tracing::warn!(%error, "{text}");
                } else {
                    tracing::warn!("{text}");
                }
            }
        }
    }

    /// A tool ended the run, or a person must give a consent. The service gets the results before the caller gets the answer.
    ///
    /// It sends nothing while another call of the batch waits. `input` is the input of the run when no model call has carried it. The
    /// first messages of the answer are from the service: `given` says how many. The service has the results in them already.
    ///
    /// # Errors
    ///
    /// The service did not take the results. The caller gets this error, and not the request to the person.
    pub(crate) async fn settle_end(
        &mut self,
        response: &mut ChatResponse,
        given: usize,
        held: &Held,
        input: Option<Vec<Message>>,
        is_ended: bool,
    ) -> Result<Option<ChatResponseUpdate>> {
        let id = response.conversation_id.clone();
        let id = id.or_else(|| self.options.conversation_id.clone());
        let Some(id) = id.filter(|id| id != LOCAL_HISTORY_CONVERSATION) else {
            return Ok(None);
        };
        let contents = || {
            let messages = response.messages.iter().enumerate();
            messages.flat_map(|(number, message)| {
                let contents = message.contents.iter();
                contents.filter(move |content| number >= given || !is_result(content))
            })
        };
        let is_own = |content: &&Content| content.as_function_result().is_some();
        let results: Vec<Content> = contents().filter(is_own).cloned().collect();
        let has_consent = contents().any(is_consent);
        if has_waiting(contents()) {
            let contents: Vec<_> = contents().cloned().collect();
            self.store_finished(&contents, held, input.as_deref())?;
            return Ok(None);
        }
        if results.is_empty() || !(has_consent || is_ended) {
            return Ok(None);
        }
        let mut messages = input
            .clone()
            .unwrap_or_else(|| vec![Message::tool(results.clone())]);
        for message in &mut messages {
            message.contents.retain(|content| !is_consent(content));
        }
        messages.retain(|message| !message.contents.is_empty());
        let mut options = self.settlement_options();
        options.conversation_id = Some(id);
        let Answer {
            response: settled,
            ended,
        } = match self.send_settlement(messages, options).await {
            Ok(answer) => answer,
            Err(error) => {
                self.keep_answer(response);
                if !self.keep_accepted(&error) {
                    let input = input.map_or_else(Input::default, |_| self.kept_input());
                    self.record_unsent(input, &results, Vec::new());
                }
                return Err(error);
            }
        };
        self.close_record(true);
        let taken = self.take_settlement(&settled, response);
        let verdict = self.end_call(ended).await;
        if let Err(error) = taken.and(verdict) {
            self.keep_answer(response);
            return Err(error);
        }
        let mut update = ChatResponseUpdate::new(self.usage.total().into_iter().collect());
        update.response_id = settled.response_id;
        update.conversation_id = settled.conversation_id;
        Ok(Some(update))
    }

    /// The service took the results, so the conversation goes on from there, also when the rest of its answer is wrong.
    fn take_settlement(
        &mut self,
        settled: &ChatResponse,
        response: &mut ChatResponse,
    ) -> Result<()> {
        let wrong = |text| Err(Error::new(ErrorKind::ChatClientInvalidResponse, text));
        if settled.conversation_id.is_none() {
            return wrong("Function-result settlement did not return a service continuation ID.");
        }
        self.follow_service(settled);
        response
            .conversation_id
            .clone_from(&settled.conversation_id);
        if settled.response_id.is_some() {
            response.response_id.clone_from(&settled.response_id);
        }
        if settled.continuation_token.is_some() {
            return wrong("Function-result settlement returned an unfinished service response.");
        }
        let mut contents = settled
            .messages
            .iter()
            .flat_map(|message| &message.contents);
        let is_work = |content: &Content| {
            content.user_input_request
                || matches!(
                    content.kind,
                    ContentKind::FunctionCall(_)
                        | ContentKind::ApprovalRequest(_)
                        | ContentKind::ComputerCall(_)
                        | ContentKind::ShellCall(_)
                )
        };
        if contents.any(is_work) {
            return wrong(
                "The service requested new tool execution or user input while settling results.",
            );
        }
        Ok(())
    }

    /// The caller gets an error. The calls and the results of the batch are still a part of what the run made.
    fn keep_answer(&mut self, response: &ChatResponse) {
        let mut messages = response.messages.clone();
        for message in &mut messages {
            message.contents.retain(|content| !is_consent(content));
        }
        messages.retain(|message| !message.contents.is_empty());
        self.made
            .extend(messages.into_iter().map(std::sync::Arc::new));
    }

    /// No tool may run, and the service finishes the request now.
    fn settlement_options(&self) -> ChatOptions {
        let mut options = self.options.clone();
        options.tools = self.tools.snapshot();
        options.tool_choice = Some(ToolChoice::NONE);
        options.continuation_token = None;
        if let Some(background) = options.extra.get_mut("background") {
            *background = Value::Bool(false);
        }
        options
    }

    async fn send_settlement(
        &mut self,
        messages: Vec<Message>,
        options: ChatOptions,
    ) -> Result<Answer> {
        self.call_model(Ask {
            purpose: CallPurpose::Settlement,
            messages: messages.into(),
            options,
            delivery: Delivery::Whole,
            out: None,
        })
        .await
    }
}

fn is_consent(content: &Content) -> bool {
    matches!(content.kind, ContentKind::ConsentRequest(_))
}

/// True when somebody must still answer another call of the batch. A request of the service for its own tool does not count.
pub(crate) fn has_waiting<'a>(contents: impl Iterator<Item = &'a Content> + Clone) -> bool {
    let results = contents.clone().filter_map(Content::as_function_result);
    let done: HashSet<_> = results
        .map(|result| (result.id.as_deref(), result.call_id.as_str()))
        .collect();
    contents
        .filter(|content| content.user_input_request && !is_consent(content))
        .any(|content| {
            let request = content.as_approval_request();
            if request.is_some() && is_hosted_approval(content) {
                return false;
            }
            let source = request.map_or(content, |request| &*request.function_call);
            let call = source.as_function_call();
            call.is_none_or(|call| !done.contains(&(call.id.as_deref(), call.call_id.as_str())))
        })
}
