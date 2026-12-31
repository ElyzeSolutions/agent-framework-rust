//! Small workflows for the tests.

use std::sync::{Arc, Mutex};

use agent_framework_azurefunctions::{AppSettings, FunctionApp};
use agent_framework_core::types::Result;
use agent_framework_workflows::{
    AgentExecutor, Context, DataType, DataValue, Executor, SubWorkflow, Workflow, WorkflowBuilder,
};
use serde_json::Value;

use super::Stage;
use crate::host::Echo;

/// What the executors of a test saw. Each step makes its workflow new, so a test keeps its notes outside.
#[derive(Clone, Default)]
pub struct Notes(Arc<Mutex<Vec<Value>>>);

impl Notes {
    pub fn add(&self, value: impl Into<Value>) {
        self.0.lock().unwrap().push(value.into());
    }

    pub fn all(&self) -> Vec<Value> {
        self.0.lock().unwrap().clone()
    }
}

/// An app with one workflow.
pub fn app_of(make: impl Fn() -> Workflow + Send + Sync + 'static) -> FunctionApp {
    app_as(AppSettings::default(), make)
}

pub fn app_as(
    settings: AppSettings,
    make: impl Fn() -> Workflow + Send + Sync + 'static,
) -> FunctionApp {
    let mut app = FunctionApp::new(settings);
    app.add_workflow(move || Ok(make())).unwrap();
    app
}

pub fn stage(make: impl Fn() -> Workflow + Send + Sync + 'static) -> Stage {
    Stage::new(app_of(make))
}

/// A workflow with one executor.
pub fn single(name: &str, executor: &Executor) -> Workflow {
    WorkflowBuilder::new(executor).name(name).build().unwrap()
}

/// A workflow with these executors in a row.
pub fn chain(name: &str, executors: &[Executor]) -> Workflow {
    let build = WorkflowBuilder::new(&executors[0]).name(name);
    build.chain(executors).build().unwrap()
}

/// Notes its message, and gives it as an output.
pub fn echo(id: &str, notes: &Notes) -> Executor {
    let notes = notes.clone();
    let run = move |message: Value, ctx: Context<(), Value>| {
        notes.add(message.clone());
        ctx.output(message);
        async { Ok(()) }
    };
    Executor::function(id, run).unwrap()
}

/// Sends its message on.
pub fn pass(id: &str) -> Executor {
    let run = |message: Value, ctx: Context<Value>| async move {
        ctx.send(message);
        Ok(())
    };
    Executor::function(id, run).unwrap()
}

/// Its only step is wrong.
pub fn broken(id: &str, text: &'static str) -> Executor {
    use agent_framework_core::types::{Error, ErrorKind};
    let run =
        move |_: Value, _: Context| async move { Err(Error::new(ErrorKind::Other, text).into()) };
    Executor::function(id, run).unwrap()
}

/// A workflow that notes its input.
pub fn echoing(name: &'static str) -> impl Fn() -> Workflow + Send + Sync + 'static {
    move || single(name, &echo("echo", &Notes::default()))
}

/// Asks a person with the id `approval` for an answer of this type. Its output is the answer.
pub fn gate(id: &str, kind: &DataType, notes: &Notes) -> Executor {
    let (kind, notes) = (kind.clone(), notes.clone());
    let gate = Executor::builder(id)
        .on(move |question: Value, ctx: Context<(), Value>| {
            ctx.ask_value("approval", DataValue::json(question), kind.clone());
            async { Ok(()) }
        })
        .on_answer(move |_: Value, answer: Value, ctx: Context<(), Value>| {
            assert_eq!(ctx.request_id(), Some("approval"));
            notes.add(answer.clone());
            ctx.output(answer);
            async { Ok(()) }
        });
    gate.build().unwrap()
}

/// A workflow that asks a person one question.
pub fn asking(name: &str, kind: &DataType, notes: &Notes) -> Workflow {
    single(name, &gate("gate", kind, notes))
}

/// An executor with a workflow inside. The outputs of the inner one are outputs of the outer one.
pub fn inside(id: &str, inner: &Workflow) -> Executor {
    let inner = SubWorkflow::new(id, inner).direct_output();
    inner.build().unwrap()
}

/// An agent with this name as an executor.
pub fn node(id: &str, agent: &str) -> Executor {
    let agent = AgentExecutor::new(Echo::named(agent)).id(id);
    agent.build().unwrap()
}

/// `add_workflow` with a workflow that a test has already.
pub fn made(workflow: Workflow) -> impl Fn() -> Result<Workflow> + Send + Sync + 'static {
    move || Ok(workflow.clone())
}
