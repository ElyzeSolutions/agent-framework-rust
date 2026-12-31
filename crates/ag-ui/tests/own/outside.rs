//! An agent whose model and tools run in another program, for a screen.

use std::sync::Arc;

use agent_framework_ag_ui::{A2ui, A2uiAgent, AgUiAgent, RunContext};
use agent_framework_agent::with_middleware;
use agent_framework_core::types::{AgentResponse, Message};
use agent_framework_core::{Agent, AgentInfo, AgentStream, RunRequest};
use agent_framework_testkit::{FakeClient, Logs, check_passes_on, in_time, left_out_warnings};
use futures_util::StreamExt as _;
use serde_json::json;

#[derive(Default)]
struct Remote(AgentInfo);

impl Agent for Remote {
    fn info(&self) -> &AgentInfo {
        &self.0
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        // Without this the test proves nothing.
        assert!(!request.middleware.chat.is_empty() && !request.middleware.tool.is_empty());
        with_middleware(self, request, |_| {
            let answer = AgentResponse::new(vec![Message::assistant("done")]);
            AgentStream::from_response_with(answer, AgentResponse::to_updates)
        })
    }
}

/// The program gave no middleware, so a warning in each run would only confuse it.
#[tokio::test]
async fn the_middleware_for_the_screen_gives_no_warning() {
    let with_surfaces = A2uiAgent::new(Arc::new(Remote::default()), surfaces());
    for agent in [
        AgUiAgent::new(Remote::default()),
        AgUiAgent::new(with_surfaces),
    ] {
        check_no_warning(&agent).await;
    }
}

fn surfaces() -> A2ui {
    A2ui::new(Arc::new(FakeClient::default()))
}

#[test]
fn an_agent_with_surfaces_hides_nothing_of_the_inner_one() {
    check_passes_on(|agent| A2uiAgent::new(agent, surfaces()));
}

async fn check_no_warning(agent: &AgUiAgent) {
    let logs = Logs::start();
    let input = json!({"thread_id": "t", "messages": [{"role": "user", "content": "Hello"}]});
    let mut events = agent.run(serde_json::from_value(input).unwrap(), RunContext::new());
    let mut count = 0;
    in_time(async {
        while let Some(event) = events.next().await {
            event.unwrap();
            count += 1;
        }
    })
    .await;
    assert!(count > 2);
    assert_eq!(left_out_warnings(&logs), [""; 0]);
}
