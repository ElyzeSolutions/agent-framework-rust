//! The places where a run writes its record into the session.
//!
//! All of them work without `await`, so the session is complete before the next request and before a reader sees an update. A dropped
//! run needs no work at its end.

use std::collections::HashSet;
use std::sync::Arc;

use agent_framework_core::Session;
use agent_framework_core::transcript::{Origin, Transcript};
use agent_framework_core::types::{ChatResponse, Content, Error, Message, Result, Role};

use super::LOCAL_HISTORY_CONVERSATION;
use super::digest::{Counted, RequestKeys};
use super::each_call::AcceptedAnswer;
use super::held_turn::HeldTurn;
use super::open_batch::{self, OpenBatch, OpenCall};
use super::settlement::{self, Input};
use super::stopped::Unfinished;
use crate::approvals::CallRef;
use crate::batch::result::{self, NoResult};
use crate::batch::{Ended, Slot};
use crate::contents::{is_result, open_calls};
use crate::run::{Run, Setup};
use crate::{HistoryOwner, RunSession};

/// What the run remembers for its record.
#[derive(Default)]
pub(crate) struct Kept {
    /// The input of the run.
    input: Vec<Arc<Message>>,
    /// The marks of the input of the caller.
    keys: RequestKeys,
    /// Input of earlier runs that waited in the session, and that the service does not have.
    waited: Vec<Message>,
    /// Results that waited with it, in one message.
    waited_results: Option<Message>,
    /// Calls that a person or the host answered now, and that no message of the conversation has. The reader left at the question, or
    /// a history forgot them. A result without its call is an error for each service, so they are a part of the input.
    recalled: Option<Message>,
    /// The answer whose calls run next. Without it, the calls are of an earlier run, and a history or the service has them.
    answer: Option<Vec<Message>>,
    /// Late messages that are nowhere else. With a history of the program they wait for the first segment of this run. Else they wait
    /// until a request that has them is accepted.
    pub(super) late: Vec<Message>,
    /// The session has the calls of the last answer, and none of them has started.
    has_unstarted: bool,
    /// The input has results of the caller that no accepted request has carried. The caller can send them again, so a request without
    /// them would leave their calls open.
    pub(crate) has_caller_results: bool,
    /// Watches for an early end, when the program keeps stopped runs.
    pub(super) unfinished: Option<Unfinished>,
}

impl Kept {
    pub(crate) fn new(
        conversation: &Transcript,
        keys: RequestKeys,
        unfinished: Option<Unfinished>,
        waiting: &[HeldTurn],
    ) -> Self {
        let entries = conversation.entries().iter();
        let input = entries.filter(|entry| entry.origin == Origin::Input);
        let input: Vec<_> = input.map(|entry| Arc::clone(&entry.message)).collect();
        let is_result = |content: &Content| content.as_function_result().is_some();
        let has_caller_results = crate::contents::all(&input).any(is_result);
        let mut kept = Self::default();
        kept.input = input;
        kept.keys = keys;
        if let Some(first) = waiting.first() {
            // The caller did not write this input, and it can have a text that nobody allowed yet.
            let question = HeldTurn::question_of(waiting).unwrap_or_default();
            let answers = kept
                .input
                .iter()
                .filter_map(|message| only_answers(message));
            kept.input = question.into_iter().chain(answers).map(Arc::new).collect();
            kept.keys = RequestKeys::of(first.input());
        }
        kept.has_caller_results = has_caller_results;
        kept.unfinished = unfinished;
        kept
    }

    /// Tells the watch for an early end about something that the run did.
    pub(crate) fn watch(&mut self, tell: impl FnOnce(&mut Unfinished)) {
        if let Some(unfinished) = &mut self.unfinished {
            tell(unfinished);
        }
    }

    /// What waited in the session with a batch, and comes into this run with its last answer: messages of the caller, and results. No
    /// request has carried them, so they are a part of the input now.
    fn add_waited(&mut self, messages: Vec<Message>, results: Vec<Content>) {
        if self.keys.get().is_none() {
            // The marks are for what the caller sent to this run.
            self.keys = RequestKeys::of(self.input.iter().map(|message| &**message));
        }
        self.has_caller_results |= !results.is_empty();
        // The input of this run can have some of the results already. A caller can leave the framework id out.
        let (mut named, mut unnamed) = (HashSet::new(), Vec::new());
        let sent = crate::contents::all(&self.input).filter(|content| is_result(content));
        for sent in sent.map(CallRef::of) {
            match sent.id {
                Some(id) => {
                    named.insert(id);
                }
                None => unnamed.extend(sent.call_id),
            }
        }
        let mut unnamed: Counted = unnamed.into_iter().collect();
        let mut is_sent = |result: &Content| {
            let ids = CallRef::of(result);
            ids.id.is_some_and(|id| named.contains(&id))
                || ids.call_id.is_some_and(|call_id| unnamed.take(&call_id))
        };
        let results = results.into_iter();
        let results: Vec<Content> = results.filter(|one| !is_sent(one)).collect();
        self.waited_results = (!results.is_empty()).then(|| Message::tool(results));
        self.waited = messages;
    }

    /// The calls come from the record of the session, not from the conversation.
    pub(crate) fn recall<'a>(&mut self, calls: impl Iterator<Item = &'a Content>) {
        let calls: Vec<Content> = calls.map(Content::detached).collect();
        self.recalled = (!calls.is_empty()).then(|| Message::new(Role::ASSISTANT, calls));
    }

    pub(crate) fn take_recalled(&mut self) -> Option<Message> {
        self.recalled.take()
    }

    /// The results in the input, also the ones that waited.
    pub(super) fn results(&self) -> impl Iterator<Item = &Content> {
        let contents = self.messages().flat_map(|message| &message.contents);
        contents.filter(|content| is_result(content))
    }

    pub(super) fn messages(&self) -> impl Iterator<Item = &Message> {
        let input = self.input.iter().map(|message| &**message);
        let waited = self.waited.iter().chain(&self.waited_results);
        self.recalled.iter().chain(waited).chain(input)
    }

    fn input(&self) -> Input {
        Input {
            messages: self.messages().cloned().collect(),
            keys: self.keys.get(),
        }
    }
}

impl Setup {
    /// The session of the caller. Another one is lost after the run, so a record in it helps nobody.
    pub(super) fn caller_session(&self) -> Option<&Session> {
        match &self.session {
            RunSession::Caller(session) => Some(session),
            _ => None,
        }
    }

    /// Directly before a tool starts, and before the observer hears of it.
    pub(crate) fn keep_start(&self, call: &Content) -> Result<()> {
        self.caller_session()
            .map_or(Ok(()), |session| open_batch::start(session, call))
    }

    /// Directly after a tool ended, and before the observer hears of it. The open batch in the session gets the result.
    pub(crate) fn keep_result(&self, call: &Content, ended: &Ended) -> Result<()> {
        self.caller_session().map_or(Ok(()), |session| {
            open_batch::end(session, call, &ended.contents)
        })
    }

    /// True when the session has the results of each batch before the next model call.
    pub(super) fn keeps_record(&self) -> bool {
        self.record_session().is_some()
    }

    /// The session, when the program keeps the history. It must have the results of each batch before the next model call.
    fn record_session(&self) -> Option<&Session> {
        let session = self.caller_session();
        session.filter(|_| self.history == HistoryOwner::Program)
    }
}

impl Run {
    /// Before a batch of a new answer. The batch of an approval has no answer.
    pub(crate) fn keep_answer_of_batch(&mut self, response: &ChatResponse) {
        if self.setup.record_session().is_some() {
            self.kept.answer = Some(response.messages.clone());
        }
    }

    /// Directly after an answer, and before the first `await` behind it. The service or a history has the calls of this answer now, and
    /// it refuses each later request until they have results. So an error, a drop or a crash before the batch must not lose them.
    pub(crate) fn keep_unstarted(&mut self, response: &ChatResponse) -> Result<()> {
        let is_local = response.conversation_id.as_deref() == Some(LOCAL_HISTORY_CONVERSATION);
        if self.setup.caller_session().is_none()
            || !(is_local || self.service_conversation().is_some())
        {
            return Ok(());
        }
        let calls = open_calls(&response.messages);
        let calls: Vec<OpenCall> = calls.iter().map(|call| OpenCall::new(call, [])).collect();
        if calls.is_empty() {
            return Ok(());
        }
        self.write_batch(calls, Some(response.messages.clone()))?;
        self.kept.watch(Unfinished::kept_calls);
        self.kept.has_unstarted = true;
        Ok(())
    }

    /// The caller must answer the calls, or the batch has its own entry now.
    pub(crate) fn forget_unstarted(&mut self) {
        if std::mem::take(&mut self.kept.has_unstarted) {
            self.forget_open_batch();
        }
    }

    /// The run ends between an answer and its batch. What the run made has a result for each call, so a program can save it.
    pub(crate) fn end_unstarted(&mut self, response: ChatResponse) {
        let calls = open_calls(&response.messages);
        let results = calls
            .iter()
            .map(|call| result::none(call, NoResult::NotStarted));
        let results: Vec<Content> = results.collect();
        let results = (!results.is_empty()).then(|| Message::tool(results));
        let messages = response.messages.into_iter().chain(results);
        self.made.extend(messages.map(Arc::new));
    }

    /// Before the first call of a batch starts. After a crash or a drop, the session says which calls had started.
    pub(crate) fn open_batch(&mut self, calls: &[Slot]) -> Result<()> {
        let answer = self.kept.answer.take();
        self.forget_unstarted();
        let Some(session) = self.setup.caller_session() else {
            return Ok(());
        };
        let is_recorded = self.setup.record_session().is_some();
        if !is_recorded && self.service_conversation().is_none() {
            return Ok(());
        }
        open_batch::close(session)?;
        // A history of the program has the known results, or gets them with the input.
        let calls = calls.iter().filter(|slot| !(is_recorded && slot.is_known));
        let calls: Vec<OpenCall> = calls.filter_map(open_call).collect();
        if calls.is_empty() {
            return Ok(());
        }
        self.write_batch(calls, answer)?;
        self.kept.watch(Unfinished::recorded);
        Ok(())
    }

    fn write_batch(&self, calls: Vec<OpenCall>, answer: Option<Vec<Message>>) -> Result<()> {
        let Some(session) = self.setup.caller_session() else {
            return Ok(());
        };
        let is_recorded = self.setup.record_session().is_some();
        let mut batch = OpenBatch {
            calls,
            ..OpenBatch::default()
        };
        if is_recorded {
            batch.messages.clone_from(&self.kept.late);
            batch.messages.extend(answer.unwrap_or_default());
            if !settlement::has_input(session)? {
                let input = self.kept.input();
                batch.input_messages = input.messages;
                batch.request_keys = input.keys;
            }
        } else {
            // The results that waited are calls of the batch.
            batch.input_messages.clone_from(&self.kept.waited);
            batch.request_keys = Some(Vec::new());
        }
        open_batch::open(session, batch);
        if is_recorded {
            self.forget_taken()?;
        }
        Ok(())
    }

    /// After a batch, before the next model call and before the reader sees the results.
    pub(crate) fn record_batch(&mut self, response: &ChatResponse) -> Result<()> {
        self.record(&response.messages)
    }

    /// After the calls of an earlier run: approved ones, and ones that waited for the caller. Only the results go into the record,
    /// because a history or the service has the calls. A second copy of a call makes a conversation unusable.
    pub(crate) fn record_replay(&mut self, results: &[Content]) -> Result<()> {
        if results.is_empty() {
            return Ok(());
        }
        self.record(&[Message::tool(results.to_vec())])
    }

    /// After a batch that stopped. Each call has a result. The run fails with its own error, so a problem here only goes to the log.
    pub(super) fn record_abort(&mut self, messages: &[Message]) {
        let recorded = self.record(messages);
        self.log_failure(recorded);
    }

    fn record(&mut self, messages: &[Message]) -> Result<()> {
        let Some(session) = self.setup.record_session() else {
            return Ok(());
        };
        let mut made = std::mem::take(&mut self.kept.late);
        made.extend_from_slice(messages);
        let input = if settlement::has_input(session)? {
            Input::default()
        } else {
            self.kept.input()
        };
        settlement::add(session, input, made)?;
        open_batch::remove(session);
        self.kept.watch(Unfinished::recorded);
        // A batch that only waits has no result, and then the record does not have the late messages.
        if settlement::has_input(session)? {
            self.forget_taken()?;
        }
        Ok(())
    }

    /// The run took a late message. The record gets it behind the results that it has. `false`: there is no such record yet.
    pub(crate) fn record_late(&mut self, message: &Message) -> Result<bool> {
        if let Some(session) = self.setup.record_session() {
            let is_recorded = settlement::add_later(session, message)?;
            if !is_recorded {
                self.kept.late.push(message.clone());
            }
            return Ok(is_recorded);
        }
        self.kept.late.push(message.clone());
        self.setup
            .caller_session()
            .map_or(Ok(false), |session| open_batch::add_later(session, message))
    }

    /// The run goes on after an answer without calls, because a late message waits. The record must have the answer before that message.
    /// A service that keeps the conversation has it already.
    pub(crate) fn record_answer(&mut self, response: &ChatResponse) -> Result<()> {
        if self.setup.keeps_record() {
            for message in &response.messages {
                self.record_late(message)?;
            }
            self.kept.watch(Unfinished::recorded);
        }
        Ok(())
    }

    /// The late messages that a service has not accepted. A history of the program does not need them: its record has them.
    pub(super) fn take_late(&mut self) -> Vec<Message> {
        if self.setup.history == HistoryOwner::Program {
            return Vec::new();
        }
        std::mem::take(&mut self.kept.late)
    }

    /// The service did not take these results. The next run must send them, with the input that no request has carried, and with the
    /// messages that came after them.
    pub(super) fn record_unsent(&mut self, input: Input, results: &[Content], late: Vec<Message>) {
        let Some(session) = self.setup.caller_session() else {
            return;
        };
        let mut made = vec![Message::tool(results.to_vec())];
        let has_late = !late.is_empty();
        made.extend(late);
        let written = settlement::add(session, input, made);
        if written.is_ok() {
            open_batch::remove(session);
            if has_late {
                self.log_failure(self.forget_taken());
            }
        }
        self.log_failure(written);
    }

    /// The last answer of a batch is here, so what waited with it goes on with this run. A history of the program has it already.
    pub(crate) fn keep_waited(&mut self, messages: Vec<Message>, results: Vec<Content>) {
        if self.setup.record_session().is_none() {
            self.kept.add_waited(messages, results);
        }
    }

    /// The input of the run and its marks, for [`record_unsent`](Self::record_unsent).
    pub(super) fn kept_input(&self) -> Input {
        self.kept.input()
    }

    /// The service accepted the request and gave a complete answer. A record goes away when the request had all its results. With a
    /// history of the program, only a save removes it.
    pub(crate) fn clear_record(&mut self) -> Result<()> {
        self.kept.has_caller_results = false;
        let Some(session) = self.setup.caller_session() else {
            // Only the service has this conversation, so the answer is all that the late messages need.
            return match self.setup.history {
                HistoryOwner::Program => Ok(()),
                HistoryOwner::Unknown => self.forget_taken(),
            };
        };
        if self.setup.history == HistoryOwner::Program {
            return Ok(());
        }
        self.kept.late.clear();
        // The request carried what had waited in the session too.
        self.kept.waited.clear();
        self.kept.waited_results = None;
        self.forget_taken()?;
        open_batch::remove(session);
        let entries = self.conversation.entries().iter();
        settlement::forget(session, entries.map(|entry| &*entry.message))?;
        // A save after this call can have emptied the record. Its marks are only for a history that the model reads. The service gets
        // each text that the caller sends.
        settlement::drop_empty(session)
    }

    /// The service took a request, and then the save of the call failed. That is no failure of the model: the conversation goes on from
    /// this answer. Its tools do not run, so its calls get a result that says so. `false`: the error is another one.
    pub(crate) fn keep_accepted(&mut self, error: &Error) -> bool {
        let Some(AcceptedAnswer(response)) = error.detail() else {
            return false;
        };
        self.fresh_results.clear();
        let cleared = self.clear_record();
        self.log_failure(cleared);
        self.follow_service(response);
        let calls = open_calls(&response.messages);
        let results = calls
            .iter()
            .map(|call| result::none(call, NoResult::NotStarted));
        let results: Vec<_> = results.collect();
        if !results.is_empty() {
            self.record_unsent(Input::default(), &results, Vec::new());
        }
        true
    }

    /// The results of the batch are at another place of the session now.
    pub(crate) fn forget_open_batch(&self) {
        if let Some(session) = self.setup.caller_session() {
            open_batch::remove(session);
        }
    }

    /// The run ended. After a good end, the caller or the service has all results. After an error, results that are nowhere else go
    /// into the record: the next run sends them first.
    pub(crate) fn close_record(&mut self, is_good: bool) {
        if is_good {
            self.log_failure(self.forget_taken());
        }
        let Some(session) = self.setup.caller_session() else {
            return;
        };
        if is_good {
            open_batch::remove(session);
        } else {
            self.log_failure(open_batch::close(session));
        }
    }

    fn log_failure(&self, result: Result<()>) {
        if let Err(error) = result {
            tracing::error!(error = %self.setup.log_text(&error), "The results of tools could not go into the session.");
        }
    }
}

/// A call that runs, or that has a result already. A part that only waits for somebody is not in the batch.
/// The results and decisions in a message of the input.
fn only_answers(message: &Message) -> Option<Message> {
    let is_answer =
        |content: &&Content| is_result(content) || content.as_approval_response().is_some();
    let answers: Vec<Content> = message.contents.iter().filter(is_answer).cloned().collect();
    (!answers.is_empty()).then(|| Message {
        contents: answers,
        ..message.clone()
    })
}

fn open_call(slot: &Slot) -> Option<OpenCall> {
    let Some(ended) = &slot.ended else {
        return Some(OpenCall::new(&slot.call, []));
    };
    let mut contents = ended.contents.iter();
    contents
        .any(is_result)
        .then(|| OpenCall::new(&slot.call, ended.contents.iter().cloned()))
}
