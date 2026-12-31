//! A server as a source of tools of an agent.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{ChatResponse, FunctionCall};
use agent_framework_core::{Agent, AgentExt, Session, keys};
use agent_framework_mcp::{McpError, McpServer, OnDemand};
use agent_framework_testkit::{FakeClient, answer, in_time, say};

use crate::support::fake::{FakeServer, text_result, tool};
use crate::support::names;
use crate::{Token, sign_in, token};

fn fake() -> FakeServer {
    let fake = FakeServer::new().with_tools([tool("a")]);
    fake.on("tools/call", |_| Ok(text_result("from the server")))
}

fn calls_a() -> ChatResponse {
    answer(vec![FunctionCall::new("c1", "a", "{}").into()])
}

fn agent(client: &FakeClient, servers: &[&McpServer]) -> ChatAgent {
    let builder = ChatAgent::builder(client.clone());
    let builder = servers.iter().fold(builder, |builder, server| {
        builder.tool_source((*server).clone())
    });
    builder.build().unwrap()
}

#[tokio::test]
async fn an_agent_calls_the_tools_of_a_server() {
    let fake = fake();
    let client = FakeClient::new([calls_a(), say("done")]);
    let agent = agent(&client, &[&fake.server()]);
    let response = in_time(agent.run("hello")).await.unwrap();
    assert_eq!(response.text(), "done");
    assert_eq!(names(&client.requests()[0].options.tools), ["a"]);
    assert_eq!((fake.connects(), fake.count("tools/call")), (1, 1));
}

#[tokio::test]
async fn an_agent_opens_and_closes_its_server() {
    let fake = fake();
    let client = FakeClient::new([say("one")]);
    let agent = agent(&client, &[&fake.server()]);
    assert_eq!(names(&agent.tools()), [""; 0]);
    in_time(agent.open()).await.unwrap();
    assert_eq!(names(&agent.tools()), ["a"]);
    in_time(agent.close()).await.unwrap();
    in_time(agent.close()).await.unwrap();
    assert_eq!(names(&agent.tools()), [""; 0]);
    // The next run opens it again.
    in_time(agent.run("hello")).await.unwrap();
    assert_eq!(names(&client.requests()[0].options.tools), ["a"]);
    assert_eq!(fake.connects(), 2);
}

#[tokio::test]
async fn a_server_that_is_down_at_the_start_is_a_typed_error_and_can_come_back() {
    let fake = fake();
    fake.fail_connect(McpError::Lost);
    let agent = agent(&FakeClient::new([say("unused")]), &[&fake.server()]);
    let error = in_time(agent.open()).await.unwrap_err();
    assert_eq!(error.downcast_ref(), Some(&McpError::Lost));
    in_time(agent.open()).await.unwrap();
    assert_eq!(names(&agent.tools()), ["a"]);
}

#[tokio::test]
async fn a_server_with_a_sign_in_waits_for_the_person_and_shows_the_tools_of_nobody() {
    let fake = fake();
    let server = fake.builder().credentials(sign_in()).build().unwrap();
    let client = FakeClient::new([calls_a(), say("one"), calls_a(), say("two")]);
    let agent = agent(&client, &[&server]);
    // Nobody asks yet, so there is no token to connect with.
    in_time(agent.open()).await.unwrap();
    assert_eq!(fake.connects(), 0);
    for person in ["ann-1", "ben-1"] {
        in_time(agent.run("hello").value(Token(person)))
            .await
            .unwrap();
        // The tools of one person are no answer to the question which tools the agent has.
        assert_eq!(names(&agent.tools()), [""; 0]);
    }
    let seen = fake.seen("tools/call");
    let tokens: Vec<_> = seen.iter().map(|seen| token(&seen.headers)).collect();
    assert_eq!((fake.connects(), tokens), (2, vec!["ann-1", "ben-1"]));
}

#[tokio::test]
async fn two_servers_with_the_same_tool_need_a_prefix() {
    let (one, two) = (fake(), fake());
    let client = FakeClient::new([say("done")]);
    let same = agent(&client, &[&one.server(), &two.server()]);
    let error = in_time(same.run("hello")).await.unwrap_err();
    assert!(error.message().contains("tool_name_prefix"), "{error}");
    assert_eq!(client.requests().len(), 0);

    let two = two.builder().tool_name_prefix("two").build().unwrap();
    let apart = agent(&client, &[&one.server(), &two]);
    in_time(apart.run("hello")).await.unwrap();
    assert_eq!(names(&client.requests()[0].options.tools), ["a", "two_a"]);
}

#[tokio::test]
async fn an_agent_with_many_tools_shows_the_ones_that_load_others() {
    let builder = fake().builder().on_demand(OnDemand::new());
    let agent = agent(
        &FakeClient::new([say("unused")]),
        &[&builder.build().unwrap()],
    );
    in_time(agent.open()).await.unwrap();
    let loaders = ["list_mcp_tools", "load_tool", "unload_tool"];
    assert_eq!(names(&agent.tools()), loaders);
}

/// A screen writes keys of the program. It must not choose which tools the model has.
#[tokio::test]
async fn the_list_of_loaded_tools_belongs_to_the_framework() {
    let load = FunctionCall::new("c1", "load_tool", r#"{"tool": "a"}"#);
    let client = FakeClient::new([answer(vec![load.into()]), say("done")]);
    let server = fake().builder().on_demand(OnDemand::new()).build().unwrap();
    let agent = agent(&client, &[&server]);
    let session = Session::new();
    in_time(agent.run("hello").session(&session)).await.unwrap();
    let state = session.state().unwrap();
    let mut keys = state
        .iter()
        .filter(|(_, value)| value.to_string().contains(r#""a""#));
    assert!(keys.next().is_some(), "{state:?}");
    for (key, _) in state {
        assert!(!key.contains("mcp") || !keys::is_of_program(&key), "{key}");
    }
}
