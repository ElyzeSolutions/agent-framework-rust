//! The middleware of the harness around an agent that is no `ChatAgent`.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_agent::with_middleware;
use agent_framework_core::types::{AgentResponse, Message};
use agent_framework_core::{
    Agent, AgentExt as _, AgentInfo, AgentStream, MiddlewareSet, RunRequest,
};
use agent_framework_harness::looping::{AgentLoop, LoopRound};
use agent_framework_testkit::in_time;

/// An agent whose work happens in another program. It counts its runs.
struct Remote {
    info: AgentInfo,
    runs: Arc<AtomicUsize>,
}

impl Agent for Remote {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        let runs = Arc::clone(&self.runs);
        with_middleware(self, request, move |_| {
            let run = runs.fetch_add(1, Ordering::SeqCst) + 1;
            let answer = Message::assistant(format!("answer {run}"));
            AgentStream::from_response(AgentResponse::new(vec![answer]))
        })
    }
}

#[tokio::test]
async fn a_loop_runs_an_agent_of_another_program_again() {
    let runs = Arc::new(AtomicUsize::new(0));
    let info = AgentInfo {
        id: "remote".into(),
        name: None,
        description: None,
    };
    let agent = Remote {
        info,
        runs: Arc::clone(&runs),
    };
    let agent_loop = AgentLoop::new(|round: &LoopRound| round.answer.text() != "answer 3");
    let run = agent.run("go");
    let run = run.middleware(MiddlewareSet::new().with_agent(agent_loop));
    let response = in_time(run).await.unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 3);
    assert!(response.text().ends_with("answer 3"));
}
