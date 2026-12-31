//! Workflows for the tests of the host.

use std::sync::Arc;

use agent_framework_agent::SessionKey;
use agent_framework_core::types::{AgentResponse, Error, ErrorKind, Message, Result};
use agent_framework_core::{RunRequest, StopToken};
use agent_framework_hosting::{Owner, WorkflowState};
use agent_framework_testkit::{Act, ActingAgent, in_time, text_updates};
use agent_framework_workflows::{
    Context, Executor, Workflow, WorkflowBuilder, WorkflowData, WorkflowResult, WorkflowRun,
};
use tokio::sync::Semaphore;

type Yields = Context<(), String>;

pub fn messages(text: &str) -> Vec<Message> {
    vec![Message::user(text)]
}

/// The key of a conversation of one person.
pub fn key(state: &WorkflowState, id: &str) -> SessionKey {
    state.key(&Owner::new("ana").unwrap(), id).unwrap()
}

/// One turn from the begin to the end.
pub async fn turn(
    state: &WorkflowState,
    id: &str,
    begin: impl FnOnce(&Workflow) -> WorkflowRun,
) -> Result<WorkflowResult> {
    in_time(async {
        let turn = state.open(&key(state, id), &StopToken::new()).await?;
        turn.run(begin).await
    })
    .await
}

/// One turn with this input.
pub async fn say(
    state: &WorkflowState,
    id: &str,
    input: impl WorkflowData,
) -> Result<WorkflowResult> {
    turn(state, id, |workflow| workflow.run(input)).await
}

/// The texts of the outputs.
pub fn texts(result: &WorkflowResult) -> Vec<String> {
    let answers = result.outputs::<AgentResponse>().into_iter();
    let answers = answers.map(|answer| answer.text());
    answers.chain(result.outputs::<String>()).collect()
}

/// An agent that says the last message again.
pub fn echo_agent() -> ActingAgent {
    let last = |request: &RunRequest| request.input.last().map_or_default(Message::text);
    let agent = ActingAgent::new(Act::decide(move |request| {
        Act::Stream(text_updates("m", &[&last(request)]))
    }));
    agent.with_info(|info| info.name = Some("echo".into()))
}

/// A workflow with one agent.
pub fn with_agent(agent: ActingAgent) -> Result<Workflow> {
    let agent = Arc::new(agent);
    WorkflowBuilder::new(&agent).name("echo").build()
}

pub fn echo() -> Result<Workflow> {
    with_agent(echo_agent())
}

/// Says a text again.
pub fn text_echo() -> Result<Workflow> {
    let echo = Executor::function("echo", |text: String, ctx: Yields| async move {
        ctx.output(format!("echo:{text}"));
        Ok(())
    })?;
    WorkflowBuilder::new(&echo).name("text").build()
}

fn count(ctx: &Yields) -> Result<()> {
    let count = ctx.get_state::<u32>("count")?.unwrap_or_default() + 1;
    ctx.set_state("count", count)?;
    ctx.output(format!("count:{count}"));
    Ok(())
}

/// Counts its turns in the state of the workflow.
pub fn counting() -> Result<Workflow> {
    let counter = Executor::function("counter", |_: String, ctx: Yields| async move {
        Ok(count(&ctx)?)
    })?;
    WorkflowBuilder::new(&counter).name("counting").build()
}

/// Counts when the test says it. `entered` gets a permit when the turn is in the workflow.
pub fn gated(entered: &Arc<Semaphore>, release: &Arc<Semaphore>) -> Result<Workflow> {
    let (entered, release) = (Arc::clone(entered), Arc::clone(release));
    let gate = Executor::function("gated", move |_: String, ctx: Yields| {
        let (entered, release) = (Arc::clone(&entered), Arc::clone(&release));
        async move {
            entered.add_permits(1);
            release.acquire().await?.forget();
            Ok(count(&ctx)?)
        }
    })?;
    WorkflowBuilder::new(&gate).name("gated").build()
}

/// Asks a person before it goes on.
pub fn approval_gate() -> Result<Workflow> {
    let gate = Executor::builder("gate")
        .on(|text: String, ctx: Yields| async move {
            ctx.ask::<String, String>(text);
            Ok(())
        })
        .on_answer(|_: String, answer: String, ctx: Yields| async move {
            ctx.output(format!("approved:{answer}"));
            Ok(())
        })
        .build()?;
    WorkflowBuilder::new(&gate).name("gate").build()
}

/// Asks a person and sends work to another executor in the same round.
pub fn fan_out() -> Result<Workflow> {
    let start = Executor::builder("start")
        .on(|text: String, ctx: Context<String>| async move {
            ctx.ask::<String, String>(text.clone());
            ctx.send(text);
            Ok(())
        })
        .on_answer(|_: String, _: String, _: Context<String>| async move { Ok(()) })
        .build()?;
    let downstream = Executor::function("downstream", |text: String, ctx: Yields| async move {
        ctx.output(format!("downstream:{text}"));
        Ok(())
    })?;
    let build = WorkflowBuilder::new(&start).edge(&start, &downstream);
    build.name("fan-out").build()
}

/// Counts in the first round and fails in the second one, when the text is `bad`.
pub fn failing() -> Result<Workflow> {
    let first = Executor::function("first", |text: String, ctx: Context<String>| async move {
        let count = ctx.get_state::<u32>("count")?.unwrap_or_default() + 1;
        ctx.set_state("count", count)?;
        ctx.send(format!("{text}:{count}"));
        Ok(())
    })?;
    let second = Executor::function("second", |text: String, ctx: Yields| async move {
        if text.starts_with("bad") {
            return Err(Error::new(ErrorKind::Agent, "the step failed").into());
        }
        ctx.output(text);
        Ok(())
    })?;
    let build = WorkflowBuilder::new(&first).edge(&first, &second);
    build.name("failing").build()
}
