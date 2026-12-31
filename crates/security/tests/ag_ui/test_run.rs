//! `ag-ui/tests/ag_ui/test_run.py`.

use agent_framework_ag_ui::{AgUiAgent, RequestFacts, RunInput};
use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Content, FunctionCall};
use agent_framework_core::{Agent, AgentInfo, AgentStream, MiddlewareSet, RunRequest};
use agent_framework_security::LabelTracker;
use agent_framework_testkit::{FakeClient, answer, in_time, say, tool};
use futures_util::StreamExt as _;
use serde_json::json;

/// An agent that does not say which keys of the session belong to the one inside.
struct Silent(ChatAgent);

impl Agent for Silent {
    fn info(&self) -> &AgentInfo {
        self.0.info()
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        self.0.respond(request)
    }
}

/// AG-UI knows the key by its name. A broken state under it would make the call fail, so the client did not write it.
#[tokio::test]
async fn test_standalone_fides_default_state_key_matches_core() {
    let read = tool("read", &[], |_| "value".to_owned());
    let call: Content = FunctionCall::new("call-1", "read", "{}").into();
    let client = FakeClient::new([answer(vec![call]), say("done")]);
    let agent = ChatAgent::builder(client).tools(read.clone());
    let tracker = MiddlewareSet::default().with_tool(LabelTracker::new());
    let agent = agent.middleware(tracker).build().unwrap();
    let input = json!({
        "messages": [{"role": "user", "content": "hello"}],
        "state": {"__agent_framework_fides_security__": "from the client"},
    });
    let input: RunInput = serde_json::from_value(input).unwrap();
    let events = AgUiAgent::new(Silent(agent)).run(input, RequestFacts::new());
    let events: Vec<_> = in_time(events.collect()).await;
    assert!(events.iter().all(Result::is_ok));
    assert_eq!(read.call_count(), 1);
}
