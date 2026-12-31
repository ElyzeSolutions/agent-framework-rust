//! A tool that needs no approval can never stand for one that needs it.

use agent_framework_agent::ChatAgent;
use agent_framework_core::AgentExt as _;
use agent_framework_testkit::{FakeClient, answer, tool};

use crate::support::{call, play};

/// Two tools with one name, one of them with the approval of a person.
async fn is_refused(is_free_first: bool) {
    let free = tool("deploy", &[], |_| "free".to_owned());
    let gated = tool("deploy", &[], |_| "gated".to_owned()).needs_approval();
    let mut tools = [gated.clone(), free.clone()];
    if is_free_first {
        tools.reverse();
    }
    let client = FakeClient::new([answer(vec![call("call1", "deploy")])]);
    let [first, second] = tools;
    let agent = ChatAgent::builder(client.clone()).tools(first);
    let agent = agent.build().unwrap();
    let error = play(agent.run("Hi").tool(second), false).await.unwrap_err();
    assert!(error.message().contains("deploy"), "{error}");
    assert_eq!((free.call_count(), gated.call_count()), (0, 0));
    assert_eq!(client.calls(), 0);
}

#[tokio::test]
async fn get_approval_not_required_tool_names_same_name_gated_and_free_throws() {
    is_refused(false).await;
}

#[tokio::test]
async fn get_approval_not_required_tool_names_same_name_free_listed_first_throws() {
    is_refused(true).await;
}
