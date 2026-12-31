//! Workflows for the tests.

use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{Agent, AgentInfo, AgentStream, RunRequest};
use agent_framework_foundry_hosting::WorkflowSource;
use agent_framework_foundry_hosting_a2a::{A2AWorkflowHost, HostedA2ARequest};
use agent_framework_testkit::ActingAgent;
use agent_framework_workflows::{AgentExecutor, Context, Executor, Workflow, WorkflowBuilder};

use super::card;

/// A host whose program builds a workflow for each task.
pub(crate) fn flow_host(
    make: impl Fn(&HostedA2ARequest) -> Result<Workflow> + Send + Sync + 'static,
) -> A2AWorkflowHost {
    let source = WorkflowSource::new(move |request: Arc<HostedA2ARequest>| {
        let workflow = make(&request);
        async move { workflow }
    });
    A2AWorkflowHost::new(source, card())
}

pub(crate) fn flow(start: &Executor) -> Result<Workflow> {
    WorkflowBuilder::new(start).name("minimal").build()
}

/// Says what it hears.
pub(crate) fn echo() -> Result<Workflow> {
    flow(&Executor::function(
        "echo",
        |text: String, ctx: Context<(), String>| async move {
            ctx.output(text);
            Ok(())
        },
    )?)
}

/// Shows whether somebody still has one of its agents.
#[derive(Clone, Default)]
pub(crate) struct Watch(Arc<()>);

impl Watch {
    /// How many agents live now, when this many other clones exist.
    pub(crate) fn living(&self, clones: usize) -> usize {
        Arc::strong_count(&self.0) - clones
    }

    /// A workflow that gives its text to this agent.
    pub(crate) fn asking(&self, agent: &ActingAgent) -> Result<Workflow> {
        let agent = Watched(agent.clone(), self.clone());
        let prompt =
            Executor::function("prompt", |text: String, ctx: Context<String>| async move {
                ctx.send(text);
                Ok(())
            })?;
        let agent = AgentExecutor::new(Arc::new(agent)).build()?;
        let flow = WorkflowBuilder::new(&prompt).name("agent");
        flow.edge(&prompt, &agent).build()
    }
}

struct Watched(
    ActingAgent,
    #[expect(dead_code, reason = "it counts by its life")] Watch,
);

impl Agent for Watched {
    fn info(&self) -> &AgentInfo {
        self.0.info()
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        self.0.respond(request)
    }
}
