use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Content, Message, Role};
use agent_framework_core::{AgentExt as _, ChatOptions, Session, Tool};
use agent_framework_testkit::{FakeClient, answer, contents, say, tool};
use serde_json::json;

use crate::support::{Probe, Seen, call, play};

fn lookup() -> Tool {
    tool("lookup", &[], |_| "result".to_owned())
}

fn with_tools(tools: Vec<Tool>) -> ChatOptions {
    ChatOptions {
        tools,
        ..ChatOptions::default()
    }
}

#[tokio::test]
async fn run_async_duplicate_name_within_agent_tools_throws_async() {
    let client = FakeClient::default();
    let agent = ChatAgent::builder(client.clone()).tools([lookup(), lookup()]);
    let error = match agent.build() {
        Ok(agent) => play(agent.run("Hi"), false).await.unwrap_err(),
        Err(error) => error,
    };
    assert!(error.message().contains("lookup"));
    assert_eq!(client.calls(), 0);
}

#[tokio::test]
async fn run_async_duplicate_name_within_run_tools_throws_async() {
    for is_streamed in [false, true] {
        let client = FakeClient::default();
        let agent = ChatAgent::builder(client.clone()).build().unwrap();
        let run = agent
            .run("Hi")
            .options(with_tools(vec![lookup(), lookup()]));
        let error = play(run, is_streamed).await.unwrap_err();
        assert!(error.message().contains("lookup"));
        assert_eq!(client.calls(), 0);
    }
}

#[tokio::test]
async fn run_async_duplicate_name_added_by_context_provider_throws_async() {
    let client = FakeClient::default();
    let provider = Probe::new("free", &Seen::default(), |turn| turn.add_tool(lookup()));
    let agent = ChatAgent::builder(client.clone()).tools(lookup().needs_approval());
    let agent = agent.provider(provider).build().unwrap();
    let error = play(agent.run("Hi"), false).await.unwrap_err();
    assert!(error.message().contains("lookup"));
    assert_eq!(client.calls(), 0);
}

#[tokio::test]
async fn run_async_declaration_with_additional_implementation_preserves_existing_behavior_async() {
    for (is_streamed, needs_approval) in
        [(false, false), (false, true), (true, false), (true, true)]
    {
        let body = lookup();
        let known = if needs_approval {
            body.clone().needs_approval()
        } else {
            body.clone()
        };
        let declared = Tool::declaration("lookup", "", json!({"type": "object"}));
        let client = FakeClient::new([answer(vec![call("call1", "lookup")]), say("Done")]);
        let agent = ChatAgent::builder(client.clone()).tools(declared);
        let agent = agent.tool_loop(|config| config.host_tools = vec![known]);
        let (agent, session) = (agent.build().unwrap(), Session::new());
        let run = agent.run("Look it up").session(&session);
        let mut end = play(run, is_streamed).await.unwrap();
        let requests: Vec<Content> = end
            .user_input_requests()
            .filter_map(|request| request.to_approval_response(true).ok())
            .collect();
        assert_eq!(requests.len(), usize::from(needs_approval));
        if needs_approval {
            let yes = Message::new(Role::USER, requests);
            end = play(agent.run(yes).session(&session), is_streamed)
                .await
                .unwrap();
        }
        let calls = contents(&end.messages).into_iter();
        let calls: Vec<_> = calls.filter_map(Content::as_function_call).collect();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "lookup");
        assert_eq!(body.call_count(), 0);
        assert_eq!(client.calls(), 1);
    }
}
