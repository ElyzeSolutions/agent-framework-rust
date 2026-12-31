//! The order of the steps of a run.

use agent_framework_core::types::{ChatResponse, ChatResponseUpdate, Content, Result};
use agent_framework_core::{CallPurpose, Emitter, FinalReason, ToolChoice, ToolMode};

use crate::approvals::{Held, Start};
use crate::batch::classify::{Sorted, classify_new, find};
use crate::contents::{name_of, open_calls};
use crate::recovery::{Unfinished, is_stopped_by_person};
use crate::run::Run;
use crate::{LoopAnswer, RunEnd};

/// Where updates go.
pub(crate) type Out = Emitter<ChatResponseUpdate>;

/// Runs the loop. An error gets what the run had made.
pub(crate) async fn drive(mut run: Run, out: Out) -> Result<LoopAnswer> {
    let end = if run.setup.config.is_enabled {
        rounds(&mut run, &out).await
    } else {
        one_call(&mut run, &out).await
    };
    let end = match end {
        Ok(end) => {
            run.end_budget();
            run.announce_session().await.map(|()| end)
        }
        Err(error) => {
            run.forget_refused(&error);
            Err(error)
        }
    };
    run.close_record(end.is_ok());
    let is_stopped = end.is_err() && is_stopped_by_person(&run.setup.stop);
    run.kept.end(is_stopped);
    match end {
        Ok(end) => Ok(run.finish(end)),
        Err(error) => Err(run.fail(error)),
    }
}

/// Without the loop, the caller gets the answer of the model as it is.
async fn one_call(run: &mut Run, out: &Out) -> Result<RunEnd> {
    let response = run.ask_once(out).await?;
    run.accept_last(response);
    Ok(RunEnd::Answered)
}

/// One round is: ask the model, run its calls, give the results back.
async fn rounds(run: &mut Run, out: &Out) -> Result<RunEnd> {
    run.setup.check_stop()?;
    // Before the tools that a person approved: the model could not answer after them.
    run.setup.check_delivery()?;
    // A limit that is reached already must also stop a call that a person approved.
    run.check_limits();
    // On the heap: the state of approvals is large, and most runs have none.
    if let Start::End(end) = Box::pin(run.resolve_input(out)).await? {
        return Ok(end);
    }
    run.kept.watch(Unfinished::resolved);
    if !run.has_no_tool_choice() {
        run.check_limits();
    }
    run.arrange_input();
    loop {
        run.take_late_messages().await?;
        let purpose = run.next_purpose();
        let response = run.ask(purpose, out).await?;
        let purpose = run.purpose_now(purpose);
        let calls = open_calls(&response.messages);
        if !run.has_work(&calls) {
            if let Err(error) = run.announce_session().await {
                run.end_unstarted(response);
                return Err(error);
            }
            run.forget_unstarted();
            match last_answer(run, purpose, response, !calls.is_empty()).await? {
                Some(end) => return Ok(end),
                None => continue,
            }
        }
        // The history or the service can have the calls now. A program that saves the session here would save calls without a result, so
        // the batch announces it, together with its open calls.
        if let Some(end) = run_calls(run, response, calls, out).await? {
            return Ok(end);
        }
    }
}

/// Ends the run with an answer that has no work for the loop. `None`: a late message came, and the run goes on.
async fn last_answer(
    run: &mut Run,
    purpose: CallPurpose,
    response: ChatResponse,
    has_open_calls: bool,
) -> Result<Option<RunEnd>> {
    let contents = response
        .messages
        .iter()
        .flat_map(|message| &message.contents);
    let is_waiting = has_open_calls || contents.clone().any(|content| content.user_input_request);
    if is_waiting {
        run.store_requests(&response, &Held::default())?;
        run.kept.watch(|run| run.see_waiting(&response));
        run.accept_last(response);
        return Ok(Some(RunEnd::Paused));
    }
    let limit: Option<FinalReason> = match purpose {
        CallPurpose::Final(reason) => Some(reason),
        _ => None,
    };
    if run.close_late_messages(limit.is_some()).await? {
        run.record_answer(&response)?;
        run.go_on_for_late(response);
        return Ok(None);
    }
    run.accept_last(response);
    Ok(Some(limit.map_or(RunEnd::Answered, RunEnd::Limited)))
}

/// Runs the calls of one answer. `None`: the results are in the conversation, and the model comes next.
async fn run_calls(
    run: &mut Run,
    mut response: ChatResponse,
    calls: Vec<Content>,
    out: &Out,
) -> Result<Option<RunEnd>> {
    let Sorted { steps, held } = match classify_new(calls.clone(), run) {
        Ok(sorted) => sorted,
        Err(error) => return Err(run.abort_unknown(response, calls, error).await),
    };
    run.keep_answer_of_batch(&response);
    let done = run.execute(steps, out).await;
    if let Some(error) = done.failure {
        return Err(run.abort(response, done.calls, error).await);
    }
    run.budget.tool_calls = run.budget.tool_calls.saturating_add(done.count_ran());
    let has_error = done.has_error();
    let is_ended = done.is_ended();
    let given = response.messages.len();
    let folded = crate::fold::fold(&mut response, done.into_groups());
    run.record_batch(&response)?;
    if folded.is_pause || is_ended || crate::fold::has_waiting_computer_call(&response) {
        run.store_requests(&response, &held)?;
        let settled = run
            .settle_end(&mut response, given, &held, None, is_ended)
            .await?;
        run.kept.watch(|run| run.see_waiting(&response));
        run.accept_last(response);
        run.announce_session().await?;
        for update in settled.into_iter().chain(folded.updates) {
            run.show(update, out).await;
        }
        return Ok(Some(if folded.is_pause || !is_ended {
            RunEnd::Paused
        } else {
            RunEnd::EndedByTool
        }));
    }
    run.failed_batches = if has_error { run.failed_batches + 1 } else { 0 };
    run.fresh_results = folded.results;
    run.accept(response);
    run.reset_required_choice();
    // The session has the results before the reader sees them.
    run.announce_session().await?;
    for update in folded.updates {
        run.show(update, out).await;
    }
    run.check_limits();
    Ok(None)
}

impl Run {
    /// `false`: the caller gets the answer as it is. Without tools in the request nobody here knows a call, except the one to a host
    /// tool: its gates and its approval come before the caller.
    fn has_work(&self, calls: &[Content]) -> bool {
        let host_tools = &self.setup.config.host_tools;
        let is_for_host = |call| find(name_of(call), host_tools).is_some();
        !calls.is_empty() && (!self.tools.snapshot().is_empty() || calls.iter().any(is_for_host))
    }

    /// Sends an update to the reader, when the run has updates.
    pub(crate) async fn show(&self, update: ChatResponseUpdate, out: &Out) {
        if self.setup.has_updates() {
            out.send(update).await;
        }
    }

    /// `required` is for the first answer only. The model must be able to answer with a text after it. The list of the tools that it may
    /// use holds for the whole run.
    fn reset_required_choice(&mut self) {
        let choice = self.options.tool_choice.take();
        self.options.tool_choice = match choice {
            Some(choice) if choice.mode == ToolMode::Required => {
                choice.allowed.map(|names| ToolChoice::AUTO.only(names))
            }
            other => other,
        };
    }
}
