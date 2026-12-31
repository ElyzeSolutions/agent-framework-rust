//! An agent that runs more than once for one question.

mod test_evaluate_agent_tools;

use agent_framework_core::{MiddlewareSet, Session};
use agent_framework_harness::looping::{AgentLoop, LoopRound};
use agent_framework_testkit::FakeClient;

use super::*;

/// Gives other tools in each run.
struct Changing<F> {
    runs: AtomicUsize,
    tools: F,
}

/// `tools` gets the number of the run, from 1.
fn changing<F>(tools: F) -> Changing<F>
where
    F: Fn(usize) -> Vec<Tool> + Send + Sync,
{
    Changing {
        runs: AtomicUsize::new(0),
        tools,
    }
}

impl<F> ContextProvider for Changing<F>
where
    F: Fn(usize) -> Vec<Tool> + Send + Sync,
{
    fn id(&self) -> &'static str {
        "changing"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        let run = self.runs.fetch_add(1, Ordering::Relaxed) + 1;
        for tool in (self.tools)(run) {
            turn.add_tool(tool);
        }
        Box::pin(std::future::ready(Ok(())))
    }
}

/// The agent runs this many times.
fn times(runs: u32) -> AgentLoop {
    AgentLoop::new(move |round: &LoopRound| round.number < runs)
}

fn looping(
    client: FakeClient,
    tools: impl ContextProvider + 'static,
    runs: AgentLoop,
) -> ChatAgent {
    let agent = ChatAgent::builder(client).provider(tools);
    let agent = agent.middleware(MiddlewareSet::new().with_agent(runs));
    agent.build().unwrap()
}

async fn in_session(agent: &ChatAgent, is_streamed: bool) -> Answered {
    read(agent.run("Test").session(&Session::new()), is_streamed).await
}

/// The schema of a tool that takes only this number.
fn only(number: usize) -> Value {
    json!({
        "type": "object",
        "properties": {"value": {"type": "integer", "enum": [number]}},
        "required": ["value"],
    })
}
