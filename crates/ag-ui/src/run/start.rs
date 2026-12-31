//! From the request to the agent.

use std::collections::{BTreeSet, HashMap};

use agent_framework_core::types::{Content, JsonMap, Result};
use agent_framework_core::{Emitter, StopToken, Tool, ToolRunner};
use serde_json::{Value, json};

use super::decision::{Answered, Desk, Verdict};
use super::follow::Task;
use super::history::{Kind, Turn, approval_questions};
use super::input::{other_answers, read_turn};
use super::permits::Permits;
use super::session::RunSession;
use super::work::{Work, join_questions, open_thread, result_event, result_message};
use super::{
    AgUiAgent, AgUiOptions, RunContext, cleaning, confirm, follow, legacy, record, shared_state,
};
use crate::approvals::ApprovalThread;
use crate::ids::new_id;
use crate::json::{is_filled, result_text};
use crate::messages::leave_out_instructions;
use crate::protocol::{Event, EventKind, RunInput};
use crate::resume::{ResumeProblem, read_answers};
use crate::snapshots::{ThreadSession, place_results, question_id, session_id};
use crate::tools::{run_tools, tools_from_json};

fn given(id: Option<&String>) -> Option<&str> {
    id.map(String::as_str).filter(|id| !id.is_empty())
}

pub(super) async fn run(
    agent: AgUiAgent,
    input: RunInput,
    context: RunContext,
    out: Emitter<Event>,
    stop: StopToken,
) -> Result<()> {
    let options = &agent.0.options;
    let mut work = open_work(&agent, &input, &context, out).await?;
    if work.snapshots.is_enabled() && input.is_replay(false) {
        let events = work.snapshots.replay(&work.run_id)?;
        work.send_all(events).await;
        return Ok(());
    }
    let snapshots = &work.snapshots;
    let mut state = snapshots.state(input.state.as_ref(), Some(&context.default_state));
    shared_state::fill_from_schema(&mut state, &options.state_schema);
    let tools = tools_from_json(input.tools.as_deref().unwrap_or_default());
    let server_tools = agent.0.agent.tools();
    run_tools(&server_tools, &tools)?;

    let mut answers = input.answers();
    let expected = approval_questions(work.snapshots.stored());
    let kind = Kind {
        is_resume: answers.is_some(),
        has_approvals: !expected.is_empty(),
        has_service: agent.has_service(),
    };
    let sent = sent_messages(&input, options);
    let mut turn = Turn::of(sent, work.snapshots.stored(), kind)?;
    let answered = match take_answers(&work, &mut turn, &mut answers, &expected) {
        Ok(answered) => answered,
        Err(problem) => {
            work.refuse_answer(problem).await;
            return Ok(());
        }
    };
    // From here on, each way out gives the permissions back.
    let (permits, mut responses) = hold(&work, &answered)?;
    let others = other_answers(answers.as_ref(), &answered.handled);
    if !answered.results.is_empty() && responses.is_empty() && others.is_empty() {
        // The same answer came a second time. The call has run, so only its result goes out again.
        send_results(&mut work, &answered).await;
        return Ok(());
    }
    for message in others {
        turn.add(message);
    }
    let waiting = open_calls(&work, &answered);
    let repairs = !(agent.has_service() && work.snapshots.stored().is_some());
    let (mut messages, mut before) = read_turn(turn, &waiting, repairs)?;

    let only_closed = answered.is_only_cancelled();
    if messages.is_empty() && responses.is_empty() && !only_closed {
        tracing::warn!("No messages provided in AG-UI input");
        work.finish(&[]).await;
        return Ok(());
    }
    let session = open_session(&work, &input, &context, &state).await?;
    if only_closed {
        close_questions(&mut work, &session, &answered).await;
        return Ok(());
    }
    if let Some(text) = missing_tools(&permits, &server_tools, &tools) {
        permits.release(true);
        work.refuse(text, "APPROVAL_TOOL_UNAVAILABLE").await;
        return Ok(());
    }

    put_results(&mut before, &answered.results);
    let gone = answered_questions(answers.as_ref(), &answered);
    let questions = open_questions(&work, &gone);
    if let Some(answer) = confirm::confirmed(&messages) {
        let end = Confirmation {
            answer: &answer,
            question: confirm::question(&messages),
            before,
            state: &state,
        };
        confirm_change(&mut work, &session, end).await;
        return Ok(());
    }
    if work.has_safe_points() && (!answered.results.is_empty() || !gone.is_empty()) {
        let questions = join_questions(&questions, &unused_questions(&work, &permits));
        work.save(&session, before.clone(), &state, questions).await;
    }
    responses.extend(write_answers(&work, &session, &answered, &permits)?);
    messages.extend(record::answer_message(responses));
    let task = Task {
        messages: shared_state::add_state(messages, &state, &options.state_schema),
        tools,
        server_tools,
        kept_results: answered.results,
        closed: answered.over,
        facts: input,
        context,
        before,
        questions,
        state,
        session,
        permits,
        stop,
    };
    follow::run(work, task).await
}

/// The messages of the client. Only a program that trusts it takes instructions from it.
fn sent_messages(input: &RunInput, options: &AgUiOptions) -> Vec<JsonMap> {
    let mut sent = input.messages.clone();
    if !options.trusts_instructions {
        leave_out_instructions(&mut sent);
    }
    sent
}

async fn send_results(work: &mut Work, answered: &Answered) {
    work.start().await;
    let results = answered.results.iter().filter_map(result_event);
    work.send_all(results).await;
    work.finish(&[]).await;
}

/// Loads the stored conversation and its open questions.
async fn open_work(
    agent: &AgUiAgent,
    input: &RunInput,
    context: &RunContext,
    out: Emitter<Event>,
) -> Result<Work> {
    let given_thread = given(input.thread_id.as_ref());
    let given_run = given(input.run_id.as_ref());
    let thread_id = given_thread.map_or_else(new_id, str::to_owned);
    let store = agent.0.options.snapshots.clone();
    let snapshots = ThreadSession::open(store, context.scope.as_deref(), &thread_id).await?;
    let mut work = Work {
        out,
        run_id: given_run.map_or_else(new_id, str::to_owned),
        has_run_id: given_run.is_some(),
        has_thread_id: given_thread.is_some(),
        thread: ApprovalThread::new(context.approval_scope.as_deref(), &thread_id)?,
        approval_scope: context.approval_scope.clone(),
        thread_id,
        snapshots,
        is_started: false,
        agent: agent.clone(),
    };
    open_thread(&mut work.snapshots, &agent.0.approvals, &work.thread).await;
    Ok(work)
}

/// Compares the answers with the open questions. Answers in the old form come out of the messages first.
fn take_answers(
    work: &Work,
    turn: &mut Turn,
    answers: &mut Option<Value>,
    expected: &BTreeSet<String>,
) -> Result<Answered, ResumeProblem> {
    let store = &work.agent.0.approvals;
    let thread = &work.thread;
    if answers.is_none() {
        *answers = legacy::take_answers(turn, store, thread)?;
    }
    let answered = Desk { store, thread }.answer(answers.as_ref(), expected);
    if let Err(problem) = &answered {
        let read = answers.as_ref().map(read_answers).into_iter().flatten();
        let mut statuses = read.map(|answer| answer.status);
        let closes = statuses.any(|status| status.as_deref() == Some("cancelled"));
        if problem.code == "APPROVAL_RESUME_NOT_FOUND" && closes {
            // The person closed something that the server does not know. A hidden decision must not run later.
            store.remove_session(thread);
        }
    }
    answered
}

/// Holds the permissions of these answers and of the decisions that the agent kept. Gives the new decisions for the agent.
///
/// # Errors
///
/// A decision that the agent kept is too old. Then the new ones go back too.
fn hold(work: &Work, answered: &Answered) -> Result<(Permits, Vec<Content>)> {
    let store = &work.agent.0.approvals;
    let permits = Permits::new(store);
    let mut responses = Vec::new();
    for verdict in &answered.verdicts {
        let response = record::response(verdict);
        let id = verdict.approval.id;
        match answered.permits.iter().find(|permit| permit.approval == id) {
            Some(permit) => {
                permits.hold(permit.clone(), &verdict.approval, response.clone(), false);
            }
            None => permits.refuse(verdict.approval.occurrence_id()),
        }
        responses.push(response);
    }
    for (permit, approval) in store.claim_retained(&work.thread)? {
        let arguments = serde_json::from_str(&permit.arguments).unwrap_or_default();
        let verdict = Verdict {
            approval,
            is_yes: true,
            arguments,
        };
        let response = record::response(&verdict);
        permits.hold(permit, &verdict.approval, response, true);
    }
    Ok((permits, responses))
}

/// The ids of the calls that a person or the agent still works on.
fn open_calls(work: &Work, answered: &Answered) -> BTreeSet<String> {
    let mut calls = record::waiting_calls(&work.agent.0.approvals, &work.thread);
    for verdict in &answered.verdicts {
        calls.insert(verdict.approval.question.call_id.clone());
        calls.insert(verdict.approval.occurrence_id().to_owned());
    }
    calls
}

/// The session of the agent, with the approvals of the last run.
async fn open_session(
    work: &Work,
    input: &RunInput,
    context: &RunContext,
    state: &JsonMap,
) -> Result<RunSession> {
    let parts = &work.agent.0;
    let id = if parts.options.uses_thread_id {
        work.thread_id.clone()
    } else {
        session_id(context.scope.as_deref(), &work.thread_id)
    };
    let given = given(input.thread_id.as_ref());
    let stored = work.snapshots.stored();
    let session = RunSession::open(
        parts.agent.as_ref(),
        &parts.options,
        id,
        given,
        stored,
        state,
    )
    .await?;
    record::restore(&session.session, &parts.approvals, &work.thread);
    Ok(session)
}

/// The questions that this request ends.
fn answered_questions(answers: Option<&Value>, answered: &Answered) -> BTreeSet<String> {
    let answers = answers.map(read_answers).into_iter().flatten();
    let known = answered.handled.union(&answered.over).cloned();
    known.chain(answers.map(|answer| answer.id)).collect()
}

/// The stored questions that still wait. Without any answer the conversation went on, and nobody waits.
fn open_questions(work: &Work, gone: &BTreeSet<String>) -> Vec<JsonMap> {
    if gone.is_empty() {
        return Vec::new();
    }
    work.snapshots.interrupts_without(gone)
}

/// The stored questions that got a yes. The calls have not run yet. When the run fails before that, the questions are still there.
fn unused_questions(work: &Work, permits: &Permits) -> Vec<JsonMap> {
    let mut stored = work.snapshots.interrupts_without(&BTreeSet::new());
    stored.retain(|question| question_id(question).is_some_and(|id| permits.has_question(&id)));
    stored
}

/// Writes the answered questions into the session. Gives the answers that the agent still misses from earlier tries.
fn write_answers(
    work: &Work,
    session: &RunSession,
    answered: &Answered,
    permits: &Permits,
) -> Result<Vec<Content>> {
    let (session, verdicts) = (&session.session, &answered.verdicts);
    if verdicts.is_empty() {
        return Ok(Vec::new());
    }
    record::write_questions(session, verdicts)?;
    let store = &work.agent.0.approvals;
    let missed = record::leftovers(session, store, &work.thread, verdicts)?;
    let missed = missed.iter().map(|verdict| {
        permits.refuse(verdict.approval.occurrence_id());
        record::response(verdict)
    });
    Ok(missed.collect())
}

/// Does this program have the code of the tool?
pub(super) fn runs_here(tool: &Tool) -> bool {
    matches!(tool.runner(), ToolRunner::Local(_))
}

/// Tells which approved tools are not here now.
fn missing_tools(permits: &Permits, server: &[Tool], client: &[Tool]) -> Option<String> {
    let known: HashMap<&str, &Tool> = server
        .iter()
        .chain(client)
        .map(|it| (it.name(), it))
        .collect();
    let is_missing = |name: &String| {
        let tool = known.get(name.as_str());
        !tool.is_some_and(|tool| runs_here(tool))
    };
    let missing: BTreeSet<String> = permits
        .local_tools()
        .into_iter()
        .filter(is_missing)
        .collect();
    if missing.is_empty() {
        return None;
    }
    let names = missing.into_iter().collect::<Vec<_>>().join(", ");
    Some(format!(
        "Approved tool(s) {names} are temporarily unavailable; retry the approval later."
    ))
}

/// Puts results of approved calls into the conversation.
pub(super) fn put_results(before: &mut Vec<JsonMap>, results: &[Content]) {
    replace_answers(before, results);
    let has_decisions =
        |message: &JsonMap| message.get("function_approvals").is_some_and(is_filled);
    if results.is_empty() && !before.iter().any(has_decisions) {
        return;
    }
    let rest = place_results(before, results.iter().filter_map(result_message).collect());
    before.extend(rest);
}

/// Replaces answers of the person with these results.
pub(super) fn replace_answers(before: &mut [JsonMap], results: &[Content]) {
    let texts: HashMap<String, String> = results
        .iter()
        .filter_map(|content| {
            let result = content.as_function_result()?;
            let text = result.result.as_ref().map_or_else(String::new, result_text);
            Some((result.call_id.clone(), text))
        })
        .collect();
    cleaning::replace_answers(before, &texts);
}

/// The person closed all questions. No agent works.
async fn close_questions(work: &mut Work, session: &RunSession, answered: &Answered) {
    work.start().await;
    work.agent.0.approvals.remove_session(&work.thread);
    let over = if answered.over.is_empty() {
        &answered.cancelled
    } else {
        &answered.over
    };
    work.snapshots.clear_interrupts(Some(over)).await;
    if let Some(stored) = work.snapshots.stored() {
        let mut stored = stored.clone();
        stored.session_state = session.continuation();
        work.snapshots.save(stored).await;
    }
    work.finish(&[]).await;
}

struct Confirmation<'a> {
    answer: &'a JsonMap,
    question: Option<String>,
    before: Vec<JsonMap>,
    state: &'a JsonMap,
}

/// The person answered a question about the state. The text is fixed, so the model is not needed.
async fn confirm_change(work: &mut Work, session: &RunSession, end: Confirmation<'_>) {
    let id = new_id();
    let text = confirm::reply(end.answer);
    let mut messages = end.before;
    let reply = json!({"id": id, "role": "assistant", "content": text});
    messages.extend(reply.as_object().cloned());
    let gone: BTreeSet<String> = end.question.into_iter().collect();
    let questions = work.snapshots.interrupts_without(&gone);
    work.start().await;
    work.save(session, messages, end.state, questions).await;
    let message_id = id;
    let events: [Event; 3] = [
        EventKind::TextMessageStart {
            message_id: message_id.clone(),
            role: "assistant".into(),
            name: None,
        }
        .into(),
        EventKind::TextMessageContent {
            message_id: message_id.clone(),
            delta: text,
        }
        .into(),
        EventKind::TextMessageEnd { message_id }.into(),
    ];
    work.send_all(events).await;
    work.finish(&[]).await;
}
