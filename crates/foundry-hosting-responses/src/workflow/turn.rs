//! One turn of a workflow, from the state of its conversation to the saved answer.

use std::collections::BTreeMap;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use agent_framework_foundry_hosting::{HostedWorkflowRun, TurnAction, TurnRequest, log_failure};
use futures_util::FutureExt as _;
use serde_json::{Value, json};

use super::Host;
use super::flow::Flow;
use super::replies::OpenQuestions;
use super::snapshot::{is_of_server, is_omitted};
use crate::answer::End;
use crate::clean::PRIVATE;
use crate::failure::{Failure, Result};
use crate::output::Output;
use crate::server::{Exchange, Sink};

/// On an answer: the ids of the caller for the questions that this turn answers, by the ids of the agents.
const ANSWERED: &str = "_foundry_mcp_approval_wire_ids";
const NOT_STORED: &str = "The output of this response was larger than max_stored_output_bytes and was not stored, so the response cannot be recovered.";

pub(super) async fn turn(
    host: &Host,
    exchange: &Exchange,
    output: &mut Output,
    sink: &Sink,
) -> Result<End> {
    let ready = exchange.unless_stopped(Box::pin(prepare(host, exchange, output)));
    let mut run = ready.await.ok_or_else(Failure::stopped)??;
    // Nobody drops this work, because a conversation that is only half taken stays closed for a while.
    let end = match run.claim().await {
        Ok(()) => work(host, exchange, output, sink, &mut run).await,
        Err(error) => Err(Failure::from(error).at("input validation")),
    };
    let Err(failure) = end else {
        return end;
    };
    // Nobody knows which effects the turn had, so no other turn goes on from here.
    let Err(error) = run.abort().await else {
        return Err(failure);
    };
    let what = "Native workflow abort persistence failed";
    log_failure(&host.telemetry, what, &error);
    Err(Failure::public(
        "Workflow persistence failed; start a fresh workflow lineage and inspect the host logs.",
    ))
}

/// Checks everything that the turn needs. Nothing is taken yet, so the caller can send another request after a failure.
async fn prepare(
    host: &Host,
    exchange: &Exchange,
    output: &mut Output,
) -> Result<HostedWorkflowRun> {
    let mut request = exchange.request()?;
    let workflow = host.workflow.resolve(&Arc::new(request.clone())).await;
    let workflow = workflow.map_err(|error| Failure::from(error).at("preparation"))?;
    let wanted = TurnRequest {
        response_id: exchange.id.to_string(),
        previous_response_id: exchange.previous.as_deref().map(str::to_owned),
        conversation_id: exchange.conversation.as_deref().map(str::to_owned),
        is_stateless: !exchange.mode.stored,
        is_recovery: exchange.is_recovery,
        ..TurnRequest::default()
    };
    let (scope, context) = (&request.scope, &request.context);
    let run = host.states.prepare(workflow, scope, context, &wanted).await;
    let mut run = run.map_err(|error| Failure::from(error).at("scoped continuation"))?;
    if exchange.is_recovery {
        let checked = run.check_recovery().map_err(Failure::from);
        checked.map_err(|failure| failure.at("input validation"))?;
        restore(exchange, output, &run)?;
        return Ok(run);
    }
    let open = OpenQuestions {
        ids: run.approvals().clone(),
        questions: run.pending(),
    };
    let answered = open.approval_ids();
    request.open = Some(Arc::new(open));
    let turn = (host.parse)(Arc::new(request)).await;
    let turn = turn.map_err(|error| Failure::from(error).at("input parsing"))?;
    let is_answer = matches!(turn.action, TurnAction::Replies(_));
    let checked = run.check_turn(turn).await;
    checked.map_err(|error| Failure::from(error).at("input validation"))?;
    if is_answer {
        carry_over(output, &run, answered)?;
    }
    Ok(run)
}

/// Takes the citations that wait for a text, and the ids of the questions that this turn answers.
fn carry_over(
    output: &mut Output,
    run: &HostedWorkflowRun,
    answered: BTreeMap<String, String>,
) -> Result<()> {
    if !answered.is_empty() {
        let notes = &mut output.answer.notes;
        notes.insert(ANSWERED.to_owned(), json!(answered));
        output.add_question_ids(answered);
    }
    let before = run
        .previous_snapshot()
        .and_then(|before| before.get(PRIVATE));
    match before {
        Some(Value::Object(notes)) => output.take_sources(notes),
        None => Ok(()),
        Some(_) => {
            let failure = Failure::broken("The previous workflow output metadata is invalid.");
            Err(failure.at("input validation"))
        }
    }
}

/// Goes back to the answer that belongs to the checkpoint.
fn restore(exchange: &Exchange, output: &mut Output, run: &HostedWorkflowRun) -> Result<()> {
    let Some(snapshot) = run.snapshot().filter(|it| !is_omitted(Some(it))) else {
        return Ok(());
    };
    if snapshot.get("id").and_then(Value::as_str) != Some(&*exchange.id) {
        return Err(Failure::public(
            "The recovered output does not match this exact outer response.",
        ));
    }
    output.go_back_to(snapshot.clone(), is_of_server)?;
    let Some(answered) = output.answer.notes.get(ANSWERED) else {
        return Ok(());
    };
    let answered: BTreeMap<String, String> = serde_json::from_value(answered.clone())
        .map_err(|_| Failure::broken("The persisted approval identity metadata is invalid."))?;
    output.add_question_ids(answered);
    Ok(())
}

/// The part of the turn after its claim.
async fn work(
    host: &Host,
    exchange: &Exchange,
    output: &mut Output,
    sink: &Sink,
    run: &mut HostedWorkflowRun,
) -> Result<End> {
    if exchange.is_recovery && is_omitted(run.snapshot()) {
        return Err(without_output(run).await);
    }
    let mut flow = Flow::new(host, exchange, sink, output, run);
    // The conversation must not wait for ever for a turn that panicked.
    let end = AssertUnwindSafe(flow.go()).catch_unwind().await;
    let end =
        end.unwrap_or_else(|_| Err(Failure::broken("The workflow panicked.").at("execution")));
    if end.is_err() {
        flow.fail();
    }
    end
}

/// The lost process had saved the state, but the answer was too large. A finished turn can still go on with another request.
async fn without_output(run: &mut HostedWorkflowRun) -> Failure {
    if !run.has_finished_answer() {
        return Failure::public(format!("{NOT_STORED} Start a fresh workflow lineage."));
    }
    let snapshot = run.snapshot().cloned();
    if let Err(error) = run.commit(snapshot).await {
        return Failure::from(error).at("input validation");
    }
    Failure::public(format!(
        "{NOT_STORED} The workflow turn completed; continue from this response."
    ))
}
