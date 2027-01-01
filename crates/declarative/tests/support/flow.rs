//! Runs a workflow from a definition and shows what it left.
#![expect(
    clippy::needless_pass_by_value,
    reason = "a test writes `json!` in place"
)]

use std::sync::Arc;

use agent_framework_core::types::Error;
use agent_framework_declarative::{
    ExternalInputRequest, ExternalInputResponse, WorkflowDefinition, WorkflowFactory,
};
use agent_framework_testkit::in_time;
use agent_framework_workflows::{
    CheckpointStorage as _, EdgeGroup, Executor, InMemoryCheckpointStorage, Workflow, WorkflowData,
    WorkflowResult,
};
use serde_json::{Value, json};

/// The key of the state of a workflow in a checkpoint.
pub const STATE: &str = "_declarative_workflow_state";

/// A workflow with its checkpoints.
pub struct Flow {
    pub workflow: Workflow,
    pub storage: Arc<InMemoryCheckpointStorage>,
}

/// What one run left.
pub struct Ran {
    pub result: WorkflowResult,
    pub state: Value,
    /// The names of all shared values.
    pub keys: Vec<String>,
}

impl Flow {
    /// A workflow of these actions, without anything that a definition can name.
    #[track_caller]
    pub fn of(actions: Value) -> Self {
        Self::with(
            WorkflowFactory::new(),
            json!({"name": "test", "actions": actions}),
        )
    }

    /// A workflow of a whole definition.
    #[track_caller]
    pub fn with(factory: WorkflowFactory, definition: Value) -> Self {
        let workflow = factory.workflow_from_value(&definition.into());
        Self::from(workflow.unwrap())
    }

    pub fn from(workflow: Workflow) -> Self {
        Self {
            workflow,
            storage: Arc::new(InMemoryCheckpointStorage::new()),
        }
    }

    /// Runs the workflow.
    pub async fn run(&self, input: impl WorkflowData) -> Ran {
        self.try_run(input).await.unwrap()
    }

    /// The same with the error.
    pub async fn try_run(&self, input: impl WorkflowData) -> Result<Ran, Error> {
        let run = self
            .workflow
            .run(input)
            .storage(Arc::<InMemoryCheckpointStorage>::clone(&self.storage));
        let result = in_time(run.into_future()).await?;
        Ok(self.ran(result).await)
    }

    /// Goes on with an answer.
    pub async fn answer(&self, id: &str, answer: impl WorkflowData) -> Ran {
        self.try_answer(id, answer).await.unwrap()
    }

    /// The same with the error.
    pub async fn try_answer(&self, id: &str, answer: impl WorkflowData) -> Result<Ran, Error> {
        let run = self
            .workflow
            .resume()
            .answer(id, answer)
            .storage(Arc::<InMemoryCheckpointStorage>::clone(&self.storage));
        let result = in_time(run.into_future()).await?;
        Ok(self.ran(result).await)
    }

    /// Goes on in a new process: the saved run, after a change of its JSON, and a workflow that is built again. `next` gets the runs
    /// after it.
    pub async fn restored(
        &self,
        next: Workflow,
        change: impl FnOnce(&mut Value),
        id: &str,
        answer: impl WorkflowData,
    ) -> (Self, Ran) {
        let saved = self.storage.latest(self.workflow.name()).await.unwrap();
        let mut saved = serde_json::to_value(saved.unwrap()).unwrap();
        change(&mut saved);
        saved["checkpoint_id"] = "changed".into();
        let saved = serde_json::from_value(saved).unwrap();
        let next = Self::from(next);
        next.storage.save(&saved).await.unwrap();
        let run = next.workflow.resume().checkpoint("changed");
        let run = run.storage(Arc::<InMemoryCheckpointStorage>::clone(&next.storage));
        let result = in_time(run.answer(id, answer).into_future()).await.unwrap();
        let ran = next.ran(result).await;
        (next, ran)
    }

    async fn ran(&self, result: WorkflowResult) -> Ran {
        let last = self.storage.latest(self.workflow.name()).await.unwrap();
        let all = last.map_or_default(|last| last.state);
        Ran {
            result,
            state: all.get(STATE).map_or(Value::Null, plain),
            keys: all.keys().cloned().collect(),
        }
    }

    /// The ids of the nodes in their order.
    pub fn ids(&self) -> Vec<&str> {
        let nodes = self.workflow.graph().executors();
        nodes.iter().map(Executor::id).collect()
    }

    /// The edges of the nodes: source and target.
    pub fn edges(&self) -> Vec<(&str, &str)> {
        let groups = self.workflow.graph().groups().iter();
        let edges = groups.flat_map(EdgeGroup::edges);
        let edges = edges.map(|edge| (edge.source_id(), edge.target_id()));
        edges
            .filter(|(source, _)| !source.starts_with("internal"))
            .collect()
    }
}

impl Ran {
    /// The texts that the workflow gave.
    pub fn outputs(&self) -> Vec<String> {
        self.result.outputs()
    }

    /// A value of the state, for example `Local.name`. Nothing is `null`.
    pub fn get(&self, path: &str) -> &Value {
        let path = path.strip_prefix("Workflow.").unwrap_or(path);
        path.split('.')
            .fold(&self.state, |value, name| &value[name])
    }

    /// The questions of the run.
    pub fn questions(&self) -> Vec<ExternalInputRequest> {
        self.requests()
    }

    /// The questions of one type.
    pub fn requests<T: WorkflowData>(&self) -> Vec<T> {
        let requests = self.result.requests();
        requests.iter().filter_map(|one| one.data.get()).collect()
    }
}

/// The state with each exact number of the checkpoint as a number of JSON.
fn plain(saved: &Value) -> Value {
    match saved {
        Value::Object(fields) => match fields.get("$number").and_then(Value::as_str) {
            Some(number) if fields.len() == 1 => number.parse::<f64>().unwrap().into(),
            _ => {
                let fields = fields.iter();
                Value::Object(fields.map(|(name, it)| (name.clone(), plain(it))).collect())
            }
        },
        Value::Array(items) => items.iter().map(plain).collect(),
        _ => saved.clone(),
    }
}

/// Actions that begin with these variables: `{"Local.name": "Alice"}`.
pub fn after(variables: Value, actions: Value) -> Value {
    let set = |(name, value): (&String, &Value)| json!({"kind": "SetVariable", "variable": name, "value": value});
    let mut all: Vec<Value> = variables.as_object().unwrap().iter().map(set).collect();
    all.extend(actions.as_array().unwrap().iter().cloned());
    all.into()
}

/// Runs actions with an empty input.
pub async fn run(actions: Value) -> Ran {
    Flow::of(actions).run(json!({})).await
}

/// The error of a definition that gives no workflow.
#[track_caller]
pub fn refused(definition: &Value) -> Error {
    let workflow = WorkflowFactory::new().workflow_from_value(&definition.into());
    workflow.expect_err("the definition must be refused")
}

/// The error of a YAML text that gives no workflow.
#[track_caller]
pub fn refused_yaml(yaml: &str) -> Error {
    let workflow = WorkflowDefinition::from_yaml(yaml);
    let workflow = workflow.and_then(|one| WorkflowFactory::new().workflow(&one));
    workflow.expect_err("the definition must be refused")
}

/// An answer with a text.
pub fn say(text: &str) -> ExternalInputResponse {
    ExternalInputResponse::text(text)
}
