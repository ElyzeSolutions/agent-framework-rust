//! Workflows for the tests, and the way of one turn through a host.

use std::sync::Arc;

use agent_framework_core::types::{Arguments, Content, FunctionCall, JsonMap, Result};
use agent_framework_foundry_hosting::{
    HostedWorkflowRun, RequestScope, StateStores as _, TurnRequest, WorkflowConflict,
    WorkflowEvents, WorkflowStates, WorkflowTurn,
};
use agent_framework_testkit::in_time;
use agent_framework_workflows::{
    Context, DataValue, Executor, Workflow, WorkflowBuilder, WorkflowData, WorkflowEvent,
};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::recorder::Recorder;
use crate::request::{context, scope};

/// Adds its input to a sum in the shared state.
pub(crate) fn counter(id: &str) -> Executor {
    let count = |message: i64, ctx: Context<(), i64>| async move {
        let sum = ctx.get_state::<i64>("count")?.unwrap_or(0) + message;
        ctx.set_state("count", sum)?;
        ctx.output(sum);
        Ok(())
    };
    Executor::function(id.to_owned(), count).unwrap()
}

/// Asks two questions with the ids `first` and `second`.
pub(crate) fn review() -> Executor {
    let build = Executor::builder("review").on(|message: String, ctx: Context| async move {
        ctx.ask_with_id::<_, bool>("first", message.clone());
        ctx.ask_with_id::<_, bool>("second", message);
        Ok(())
    });
    let decide = |question: String, yes: bool, ctx: Context<(), String>| async move {
        ctx.output(format!("{question}:{yes}"));
        Ok(())
    };
    build.on_answer(decide).build().unwrap()
}

/// The call that a person must allow.
pub(crate) fn delete_call(path: &str) -> Content {
    let arguments = JsonMap::from_iter([("path".to_owned(), path.into())]);
    let arguments = Arguments::Map(arguments);
    let mut call = FunctionCall::new("call-1", "delete", arguments);
    call.id = Some("approval-1".to_owned());
    call.into()
}

/// Asks for an approval of [`delete_call`].
pub(crate) fn approval() -> Executor {
    let build = Executor::builder("approval").on(|path: String, ctx: Context| async move {
        let question = Content::approval_request("approval-1", delete_call(&path));
        ctx.ask_with_id::<Content, Content>("approval-1", question);
        Ok(())
    });
    let decide = |_: Content, answer: Content, ctx: Context<(), String>| async move {
        let answer = answer.as_approval_response();
        let is_yes = answer.is_some_and(|answer| answer.approved);
        ctx.output(if is_yes { "approved" } else { "rejected" }.to_owned());
        Ok(())
    };
    build.on_answer(decide).build().unwrap()
}

/// Counts down to 0, one step in each round.
pub(crate) fn countdown() -> Workflow {
    let step = |message: i64, ctx: Context<i64, i64>| async move {
        ctx.output(message);
        if message > 0 {
            ctx.send(message - 1);
        }
        Ok(())
    };
    let step = Executor::function("loop", step).unwrap();
    let build = WorkflowBuilder::new(&step).name("native-test");
    build.edge(&step, &step).build().unwrap()
}

pub(crate) fn workflow(start: &Executor) -> Workflow {
    let build = WorkflowBuilder::new(start).name("native-test");
    build.build().unwrap()
}

pub(crate) fn counting() -> Workflow {
    workflow(&counter("counter"))
}

/// A user, the stores, and the state of the workflows in them.
#[derive(Clone)]
pub(crate) struct Host {
    pub(crate) stores: Recorder,
    pub(crate) states: WorkflowStates,
    user: String,
    sandbox: String,
}

impl Host {
    pub(crate) fn new() -> Self {
        let stores = Recorder::default();
        Self {
            states: WorkflowStates::new(Arc::new(stores.clone())),
            stores,
            user: "user".to_owned(),
            sandbox: "sandbox".to_owned(),
        }
    }

    /// The same host with other requests.
    pub(crate) fn of(&self, user: &str, sandbox: &str) -> Self {
        Self {
            user: user.to_owned(),
            sandbox: sandbox.to_owned(),
            ..self.clone()
        }
    }

    pub(crate) fn deletes_old(mut self) -> Self {
        self.states = self.states.delete_old(true);
        self
    }

    pub(crate) fn scope(&self) -> RequestScope {
        scope(&context(Some("call"), Some(&self.user), &self.sandbox))
    }

    pub(crate) async fn prepare(
        &self,
        workflow: Workflow,
        request: TurnRequest,
    ) -> Result<HostedWorkflowRun> {
        let context = context(Some("call"), Some(&self.user), &self.sandbox);
        let scope = self.scope();
        let work = self.states.prepare(workflow, &scope, &context, &request);
        in_time(work).await
    }

    async fn state(&self, kind: &str, id: &str) -> Option<JsonMap> {
        let name = format!("workflow_bindings/v2/{}", self.scope().storage_key());
        let store = self.stores.open(&name, None).await.unwrap();
        let item = store.get(&key(kind, id), None).await.unwrap();
        item.map(|item| item.value)
    }

    /// The saved record of an answer.
    pub(crate) async fn record(&self, id: &str) -> Option<JsonMap> {
        self.state("response", id).await
    }

    /// The saved head of the conversation that begins with an answer.
    pub(crate) async fn head(&self, id: &str) -> Option<JsonMap> {
        self.state("lineage", id).await
    }

    /// The head as a request leaves it that stopped after its first write.
    pub(crate) async fn put_partial_claim(&self, kind: &str, id: &str, head: Value) {
        let name = format!("workflow_bindings/v2/{}", self.scope().storage_key());
        let store = self.stores.open(&name, None).await.unwrap();
        let Value::Object(head) = head else {
            panic!("a head is an object");
        };
        let rule = agent_framework_foundry_hosting::WriteRule::New;
        store.put(&key(kind, id), head, rule, None).await.unwrap();
    }
}

pub(crate) fn key(kind: &str, id: &str) -> String {
    let add = |text: String, byte: &u8| text + &format!("{byte:02x}");
    let hash = Sha256::digest(id).iter().fold(String::new(), add);
    format!("{kind}-{hash}")
}

/// A new answer.
pub(crate) fn answer(id: &str) -> TurnRequest {
    TurnRequest {
        response_id: id.to_owned(),
        ..TurnRequest::default()
    }
}

/// A new answer after another one.
pub(crate) fn after(id: &str, previous: &str) -> TurnRequest {
    TurnRequest {
        previous_response_id: Some(previous.to_owned()),
        ..answer(id)
    }
}

/// The same answer again, after the process stopped.
pub(crate) fn again(id: &str) -> TurnRequest {
    TurnRequest {
        is_recovery: true,
        ..answer(id)
    }
}

pub(crate) fn output(values: &[impl Serialize]) -> JsonMap {
    JsonMap::from_iter([("output".to_owned(), json!(values))])
}

/// The outputs until the workflow ends.
pub(crate) async fn read<T: WorkflowData>(events: &mut WorkflowEvents) -> Result<Vec<T>> {
    let mut outputs = Vec::new();
    while let Some(event) = in_time(events.next()).await {
        outputs.extend(event?.output::<T>());
    }
    Ok(outputs)
}

/// Reads until the end of a round.
pub(crate) async fn read_round(events: &mut WorkflowEvents) {
    while let Some(event) = in_time(events.next()).await {
        if matches!(event.unwrap(), WorkflowEvent::SuperstepCompleted { .. }) {
            return;
        }
    }
    panic!("the workflow has ended");
}

/// Makes the whole turn.
pub(crate) async fn finish<T: WorkflowData>(
    run: &mut HostedWorkflowRun,
    turn: WorkflowTurn,
) -> Result<Vec<T>> {
    in_time(run.check_turn(turn)).await?;
    in_time(run.claim()).await?;
    let mut events = in_time(run.start(|run| run)).await?;
    let outputs = read(&mut events).await?;
    in_time(run.stage(output(&outputs), None, None)).await?;
    in_time(run.commit(None)).await?;
    Ok(outputs)
}

/// The answers to the two questions of [`review`].
pub(crate) fn decisions(first: impl WorkflowData, second: impl WorkflowData) -> WorkflowTurn {
    let replies = [
        ("first", DataValue::new(first)),
        ("second", DataValue::new(second)),
    ];
    WorkflowTurn::replies(replies).unwrap()
}

/// The text of a conflict.
pub(crate) fn conflict<T>(result: Result<T>) -> &'static str {
    let Err(error) = result else {
        panic!("there is no conflict");
    };
    WorkflowConflict::find(&error).unwrap().message()
}

pub(crate) fn text_of<T>(result: Result<T>) -> String {
    match result {
        Ok(_) => panic!("there is no error"),
        Err(error) => error.to_string(),
    }
}
