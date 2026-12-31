//! Small workflows, and how a test runs them for a screen.

use std::collections::BTreeMap;
use std::sync::Arc;

use agent_framework_ag_ui::{AgUiWorkflow, RunContext, WorkflowWriter};
use agent_framework_core::types::{Content, Error, Message};
use agent_framework_testkit::in_time;
use agent_framework_workflows::{
    Any, CheckpointStorage, Context, DataType, DataValue, Executor, ExecutorBuilder, HandlerResult,
    InMemoryCheckpointStorage, Workflow, WorkflowBuilder, WorkflowCheckpoint, WorkflowData,
    WorkflowEvent,
};
use futures_util::StreamExt;
use serde_json::{Value, json};

use super::contents::content;
use super::flow::{each, of_type};
use super::messages::as_json;
use super::run::{agent_update, call, run_input, user};
use super::stream::interrupts_in;
use super::values::{has, items, text};

/// The context of an executor that can send and yield all.
pub type Open = Context<Any, Any>;

/// `dict`
pub type Dict = BTreeMap<String, Value>;

pub fn dict(value: &Value) -> Dict {
    serde_json::from_value(value.clone()).expect("an object")
}

/// An executor that starts with the messages of the request, and does not read them.
pub fn starts<F, R>(id: &str, act: F) -> ExecutorBuilder
where
    F: Fn(Open) -> R + Send + Sync + 'static,
    R: Future<Output = HandlerResult> + Send + 'static,
{
    Executor::builder(id).on(move |_: Vec<Message>, ctx: Open| act(ctx))
}

/// A workflow of this one executor.
pub fn alone(executor: ExecutorBuilder) -> Workflow {
    let executor = executor.build().expect("an executor");
    WorkflowBuilder::new(&executor).build().expect("a workflow")
}

/// The same, for a screen.
pub fn show(executor: ExecutorBuilder) -> AgUiWorkflow {
    AgUiWorkflow::new(alone(executor))
}

/// A workflow that yields these values, one after the other.
pub fn yields(values: Vec<DataValue>) -> AgUiWorkflow {
    show(starts("responder", move |ctx| {
        let values = values.clone();
        async move {
            for value in values {
                ctx.output(value);
            }
            Ok(())
        }
    }))
}

/// A workflow that asks this, and does nothing with the answer.
pub fn asks(request_id: &str, question: impl WorkflowData, answer: DataType) -> AgUiWorkflow {
    let (id, question) = (request_id.to_owned(), question.into_value());
    show(starts("requester", move |ctx| {
        ctx.ask_value(&id, question.clone(), answer.clone());
        async { Ok(()) }
    }))
}

/// A question about a call, as contents of the framework.
pub fn approval(id: &str, name: &str, call_id: &str, arguments: &Value) -> Content {
    content(&json!({
        "type": "function_approval_request",
        "id": id,
        "function_call": call(name, call_id, arguments.clone()),
        "user_input_request": true,
    }))
}

/// Asks for the approval of a refund, and tells how the person decided.
pub fn refund() -> ExecutorBuilder {
    let arguments = json!({"order_id": "12345", "amount": "$89.99"});
    refund_with(&arguments)
}

pub fn refund_with(arguments: &Value) -> ExecutorBuilder {
    let question = approval("approval-1", "submit_refund", "refund-call", arguments);
    starts("approval_executor", move |ctx| {
        ctx.ask_with_id::<_, Content>("approval-1", question.clone());
        async { Ok(()) }
    })
    .on_answer(|_: Content, answer: Content, ctx: Open| async move {
        let is_yes = answer.as_approval_response().is_some_and(|it| it.approved);
        let status = if is_yes { "approved" } else { "rejected" };
        ctx.output(format!("Refund tool call {status}."));
        Ok(())
    })
}

pub fn say(text: &str) -> DataValue {
    DataValue::new(text.to_owned())
}

/// An update of an agent with these contents.
pub fn update(contents: &Value, role: Option<&str>) -> DataValue {
    let mut fields = json!({"contents": contents});
    if let Some(role) = role {
        fields["role"] = role.into();
    }
    DataValue::new(agent_update(&fields))
}

/// A whole answer of an agent.
pub fn response(messages: &Value) -> DataValue {
    let answer = json!({"messages": messages});
    let answer: agent_framework_core::types::AgentResponse =
        serde_json::from_value(answer).expect("an answer");
    DataValue::new(answer)
}

pub fn storage() -> Arc<InMemoryCheckpointStorage> {
    Arc::new(InMemoryCheckpointStorage::new())
}

/// The ids of the checkpoints, the oldest first.
pub async fn checkpoints(storage: &InMemoryCheckpointStorage, workflow: &Workflow) -> Vec<String> {
    let mut all = storage.list(workflow.name()).await.expect("checkpoints");
    all.sort_by(|one, two| one.timestamp.cmp(&two.timestamp));
    all.into_iter().map(|one| one.checkpoint_id).collect()
}

/// The newest checkpoint of the workflow with this name in which somebody has to answer.
pub async fn waiting(storage: &InMemoryCheckpointStorage, name: &str) -> WorkflowCheckpoint {
    let mut all = storage.list(name).await.expect("checkpoints");
    all.retain(|one| !one.pending_request_info_events.is_empty());
    let newest = all
        .into_iter()
        .max_by(|one, two| one.timestamp.cmp(&two.timestamp));
    newest.expect("a checkpoint with a question")
}

/// Who may go on from a checkpoint.
pub fn owner(checkpoint: &WorkflowCheckpoint) -> Value {
    checkpoint.metadata["ag_ui_workflow_request_owner"].clone()
}

/// Answers a question in the old form.
pub fn answers(id: &Value, value: &Value) -> Value {
    json!({"messages": [], "resume": {"interrupts": [{"id": id, "value": value}]}})
}

/// Answers a question in the form of the protocol.
pub fn resumes(id: &str, payload: &Value) -> Value {
    let entry = json!({"interruptId": id, "status": "resolved", "payload": payload});
    json!({"messages": [], "resume": [entry]})
}

/// The same request, but it goes on from a checkpoint.
pub fn from_checkpoint(mut input: Value, id: &Value) -> Value {
    input["forwarded_props"] = json!({"checkpoint_id": id});
    input
}

/// The decision about a call in the form of the framework, with the call of the question.
pub fn decision(events: &Value, is_yes: bool) -> Value {
    let asked = asked_in(events);
    json!({
        "type": "function_approval_response",
        "approved": is_yes,
        "id": asked["id"],
        "function_call": asked["function_call"],
    })
}

/// What the workflow asked, from the end of the run.
pub fn asked_in(events: &Value) -> Value {
    interrupts_in(events)[0]["metadata"]["agent_framework"]["value"].clone()
}

/// The checkpoint of the pause.
pub fn checkpoint_in(events: &Value) -> Value {
    interrupts_in(events)[0]["metadata"]["agent_framework"]["checkpoint_id"].clone()
}

/// The first run: the person says "go".
pub async fn go(workflow: &AgUiWorkflow) -> Value {
    run(workflow, &user("go")).await
}

/// A run in the thread of the input, or in the same thread as each other run.
pub async fn run(workflow: &AgUiWorkflow, input: &Value) -> Value {
    let mut input = input.clone();
    if !has(&input, "thread_id") && !has(&input, "threadId") {
        input["thread_id"] = "thread-wf".into();
    }
    run_as(workflow, &input, RunContext::new()).await
}

/// The same for a client that keeps no ids.
pub async fn run_unnamed(workflow: &AgUiWorkflow, input: &Value) -> Value {
    run_as(workflow, input, RunContext::new()).await
}

pub async fn run_as(workflow: &AgUiWorkflow, input: &Value, context: RunContext) -> Value {
    let (events, error) = try_run(workflow, input, context).await;
    assert!(error.is_none(), "the run failed: {error:?}\n{events}");
    events
}

/// The events of a run, and its error.
pub async fn try_run(
    workflow: &AgUiWorkflow,
    input: &Value,
    context: RunContext,
) -> (Value, Option<Error>) {
    let mut stream = workflow.run(run_input(input), context);
    in_time(async {
        let mut events = Vec::new();
        while let Some(event) = stream.next().await {
            match event {
                Ok(event) => events.push(as_json(event)),
                Err(error) => return (events.into(), Some(error)),
            }
        }
        (events.into(), None)
    })
    .await
}

/// All text of the assistant in one.
pub fn texts(events: &Value) -> String {
    items(&deltas(events)).map(text).collect()
}

/// The pieces of the text.
pub fn deltas(events: &Value) -> Value {
    each(&of_type(events, "TEXT_MESSAGE_CONTENT"), "delta")
}

/// The place of the first event of this kind about this call.
pub fn place(events: &Value, kind: &str, call_id: &str) -> usize {
    items(events)
        .position(|event| event["type"] == kind && event["toolCallId"] == call_id)
        .unwrap_or_else(|| panic!("no {kind} of {call_id} in {events}"))
}

/// The place of the first event of this kind.
pub fn place_of(events: &Value, kind: &str) -> usize {
    items(events)
        .position(|event| event["type"] == kind)
        .unwrap_or_else(|| panic!("no {kind} in {events}"))
}

/// What a screen gets for these events of a workflow. A run without an error ends without a question.
pub fn written(events: &[WorkflowEvent]) -> Value {
    written_in("run", events)
}

pub fn written_in(run_id: &str, events: &[WorkflowEvent]) -> Value {
    let mut writer = WorkflowWriter::new(run_id, "thread");
    let mut all: Vec<_> = events
        .iter()
        .flat_map(|event| writer.write(event))
        .collect();
    all.extend(writer.finish(&[], None));
    as_json(all)
}

/// `_build_flight_choice_workflow`: asks for an airline, and books it.
pub fn flights() -> Workflow {
    alone(flight_choice())
}

pub fn flight_choice() -> ExecutorBuilder {
    let question = json!({
        "message": "Choose a flight",
        "options": [{"airline": "KLM"}, {"airline": "United"}],
    });
    starts("flight_choice", move |ctx| {
        ctx.ask_with_id::<_, Dict>("flight-choice", dict(&question));
        async { Ok(()) }
    })
    .on_answer(|_: Dict, answer: Dict, ctx: Open| async move {
        let airline = answer["airline"].as_str().unwrap_or_default();
        ctx.output(format!("Booked {airline}"));
        Ok(())
    })
}
