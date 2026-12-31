//! Python: `core/tests/workflow/test_workflow_kwargs.py`.

mod behind_an_agent;
mod chain;
mod inside;
mod inside_again;
mod later_runs;
mod names;

use std::sync::Arc;

use agent_framework_core::types::{Content, FunctionCall, Message};
use agent_framework_workflows::{
    AgentExecutor, Context, Executor, RunValues, SubWorkflow, Workflow, WorkflowBuilder,
    WorkflowRun,
};
use serde_json::{Value, json};

use crate::agents::{Answer, FakeAgent, answer};
use crate::helpers::done;

/// An agent that remembers what it gets.
fn capturing(name: &str) -> Arc<FakeAgent> {
    FakeAgent::saying(name, name, "response")
}

/// An agent in an executor with another id.
fn executor(agent: &Arc<FakeAgent>, id: &str) -> Executor {
    let agent = Arc::<FakeAgent>::clone(agent);
    AgentExecutor::new(agent).id(id).build().unwrap()
}

/// One agent after the other.
fn chain(agents: &[&Arc<FakeAgent>]) -> Workflow {
    let mut build = WorkflowBuilder::new(agents[0]);
    for pair in agents.windows(2) {
        build = build.edge(pair[0], pair[1]);
    }
    build.build().unwrap()
}

/// A workflow with one executor that is another workflow.
fn wrap(id: &str, inner: &Workflow) -> Workflow {
    WorkflowBuilder::new(wrapped(id, inner)).build().unwrap()
}

fn wrapped(id: &str, inner: &Workflow) -> Executor {
    let executor = SubWorkflow::new(id, inner).propagate_requests();
    executor.build().unwrap()
}

/// Gives the input to these executors at the same time.
fn fan_out(targets: &[&Executor]) -> Workflow {
    let handler = |text: String, ctx: Context<String>| async move {
        ctx.send(text);
        Ok(())
    };
    let start = Executor::function("dispatcher", handler).unwrap();
    let build = WorkflowBuilder::new(&start).fan_out(&start, targets.iter().copied());
    build.build().unwrap()
}

fn go(workflow: &Workflow) -> WorkflowRun {
    workflow.run("test".to_owned())
}

/// The values that the agent got in this run. The first one is 0.
fn given_at(agent: &FakeAgent, run: usize) -> Value {
    json!(agent.requests()[run].values.all_json())
}

fn given(agent: &FakeAgent) -> Value {
    given_at(agent, 0)
}

/// Values for all agents.
fn shared(values: Value) -> RunValues {
    let Value::Object(values) = values else {
        panic!("an object: {values}");
    };
    let all = values.into_iter();
    all.fold(RunValues::new(), |all, (name, value)| all.with(name, value))
}

/// An agent that asks for an approval in its first run.
fn approving(name: &str) -> Arc<FakeAgent> {
    FakeAgent::new(name, name, |run, _| {
        let content = if run == 1 {
            let call = FunctionCall::new("c1", "do_thing", "{}");
            Content::approval_request("r1", call)
        } else {
            Content::text("done")
        };
        Answer::Whole(answer(vec![content]))
    })
}

/// Approves the one open request.
fn approve(workflow: &Workflow) -> WorkflowRun {
    let open = workflow.open_requests();
    let asked: Content = open[0].data.get().unwrap();
    let answer = asked.to_approval_response(true).unwrap();
    workflow.resume().answer(&open[0].request_id, answer)
}

/// Asks a question. When it is taken back or answered, it yields the values of the run.
fn asking(id: &str) -> Executor {
    let build = Executor::builder(id).on(|_: String, ctx: Context| async move {
        ctx.ask_with_id::<_, String>("child-request", "Continue?".to_owned());
        Ok(())
    });
    let build = build.on_answer(
        |_: String, _: String, ctx: Context<Vec<Message>, Value>| async move {
            ctx.output(json!(ctx.values()?.all_json()));
            ctx.send(vec![Message::user("Continue after the answer")]);
            Ok(())
        },
    );
    let build = build.on_cancel(|_, ctx| async move {
        let ctx = ctx.cast::<Vec<Message>, Value>();
        ctx.output(json!(ctx.values()?.all_json()));
        ctx.send(vec![Message::user("Continue after the cancellation")]);
        Ok(())
    });
    build.build().unwrap()
}

/// The values that an executor yields in this run.
async fn yielded(run: WorkflowRun) -> Vec<Value> {
    done(run).await.outputs()
}
