//! The runner of a workflow for a screen: its threads, its checkpoints and its stored conversations.

mod checkpoints;
mod history;
mod owners;
mod replies;
mod restored;
mod said;
mod threads;

use std::sync::Arc;

use agent_framework_ag_ui::{AgUiWorkflow, MemorySnapshots, RequestFacts};
use agent_framework_workflows::{
    ExecutorBuilder, InMemoryCheckpointStorage, Workflow, WorkflowBuilder,
};

use crate::support::workflow::{Dict, Open, answers, dict, starts, texts};
use crate::support::*;

type Storage = Arc<InMemoryCheckpointStorage>;

/// A workflow with this one executor. It has the same name after each start of the program.
fn named(executor: ExecutorBuilder) -> Workflow {
    let executor = executor.build().unwrap();
    WorkflowBuilder::new(&executor)
        .name("workflow")
        .build()
        .unwrap()
}

/// `_ChoiceRecorder`: asks with the id `choice`, and writes down each answer.
fn choices(handled: &Ran) -> Workflow {
    named(recorder(handled))
}

fn recorder(handled: &Ran) -> ExecutorBuilder {
    let start = starts("choice_recorder", |ctx| async move {
        asks_choice(&ctx);
        Ok(())
    });
    records(start, handled)
}

fn asks_choice(ctx: &Open) {
    let question = json!({"message": "Choose an option"});
    ctx.ask_with_id::<_, Dict>("choice", dict(&question));
}

fn records(executor: ExecutorBuilder, handled: &Ran) -> ExecutorBuilder {
    let handled = handled.clone();
    executor.on_answer(move |_: Dict, answer: Dict, ctx: Open| {
        let selection = text(&answer["selection"]);
        handled.log(selection.as_str());
        ctx.output(format!("Chose {selection}"));
        async { Ok(()) }
    })
}

/// Who sends a request: the scope, and the thread.
#[derive(Debug, Clone, Copy)]
struct By(Option<&'static str>, Option<&'static str>);

const NOBODY: By = By(None, None);
const OWNER: By = By(Some("scope-a"), Some("thread-a"));

impl By {
    async fn send(self, runner: &AgUiWorkflow, input: &Value) -> Value {
        let mut input = input.clone();
        if let Some(thread) = self.1 {
            input["thread_id"] = json!(thread);
        }
        let context = self.0.map_or_else(RequestFacts::new, RequestFacts::scoped);
        workflow::run_as(runner, &input, context).await
    }

    async fn start(self, runner: &AgUiWorkflow) -> Value {
        self.send(runner, &user("start")).await
    }

    async fn choose(self, runner: &AgUiWorkflow) -> Value {
        self.send(runner, &choice()).await
    }
}

/// `_choice_resume()`
fn choice() -> Value {
    answers(&json!("choice"), &json!({"selection": "a"}))
}

fn choice_in(thread: &str) -> Value {
    joined(&[choice(), json!({"thread_id": thread})])
}

/// The thread that a run named.
fn reported(events: &Value) -> String {
    text(&first(events, "RUN_STARTED")["threadId"])
}

fn is_not_found(events: &Value) {
    assert_eq!(codes(events), json!(["WORKFLOW_RESUME_NOT_FOUND"]));
    assert_eq!(texts(events), "");
}

fn store() -> Arc<MemorySnapshots> {
    Arc::new(MemorySnapshots::new())
}

/// The messages of the person in the stored conversation.
async fn of_person(store: &MemorySnapshots, by: By) -> Value {
    let kept = kept(store, by.0.unwrap(), by.1.unwrap()).await;
    let messages = items(&kept["messages"]).filter(|one| one["role"] == "user");
    messages.cloned().collect()
}
