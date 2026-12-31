//! Options and values of a turn, and what a caller may not set.

use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Content, ErrorKind, JsonMap, Message};
use agent_framework_core::{ChatOptions, ClientInfo, Tool, ToolContext};
use agent_framework_foundry_hosting::{InvalidHostedRequest, RefusalKind, WorkflowTurn};
use agent_framework_testkit::{FakeClient, in_time};
use agent_framework_workflows::{AgentExecutor, Executor, RunValues, Workflow};
use serde_json::json;

use crate::flows::{Host, answer, counting, output, read, workflow};

/// A client whose service keeps the messages when nobody says something else.
fn storing() -> FakeClient {
    let info = ClientInfo {
        stores_by_default: true,
        ..ClientInfo::default()
    };
    FakeClient::default().with_info(info)
}

fn with_agent(client: &FakeClient) -> (Workflow, Executor) {
    let own = ChatOptions {
        store: Some(true),
        temperature: Some(0.2),
        ..ChatOptions::default()
    };
    let agent = ChatAgent::builder(client.clone()).name("model");
    let agent = agent.options(&own).build().unwrap();
    let executor = AgentExecutor::new(Arc::new(agent)).build().unwrap();
    (workflow(&executor), executor)
}

fn warm() -> ChatOptions {
    ChatOptions {
        temperature: Some(0.6),
        ..ChatOptions::default()
    }
}

#[tokio::test]
async fn test_shared_real_agent_options_use_the_correct_existing_boundary() {
    let client = storing();
    let (workflow, _) = with_agent(&client);
    let host = Host::new();
    let mut run = host.prepare(workflow, answer("model-turn")).await.unwrap();
    let turn = WorkflowTurn::input(vec![Message::user("hello")]).with_options(warm());
    in_time(run.check_turn(turn)).await.unwrap();
    in_time(run.claim()).await.unwrap();
    let mut events = run.start(|run| run).await.unwrap();
    read::<serde_json::Value>(&mut events).await.unwrap();
    run.stage(output(&["safe"]), None, None).await.unwrap();
    run.commit(None).await.unwrap();

    let requests = client.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].options.store, Some(false));
    assert_eq!(requests[0].options.temperature, Some(0.6));
}

fn extra(name: &str) -> ChatOptions {
    ChatOptions {
        extra: JsonMap::from_iter([(name.to_owned(), json!("forged"))]),
        ..ChatOptions::default()
    }
}

#[tokio::test]
async fn test_client_kwargs_reject_controls_in_all_namespaces() {
    let named = ChatOptions {
        conversation_id: Some("forged".to_owned()),
        ..ChatOptions::default()
    };
    let stored = ChatOptions {
        store: Some(true),
        ..ChatOptions::default()
    };
    let turn = || WorkflowTurn::input(1_i64);
    for turn in [
        turn().with_options(extra("session")),
        turn().with_options(extra("call_id")),
        turn().with_options(extra("previous_response_id")),
        turn().with_options(stored),
        turn().with_options_for("counter", named),
    ] {
        let run = Host::new().prepare(counting(), answer("one")).await;
        let error = run.unwrap().check_turn(turn).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
        let refusal = InvalidHostedRequest::find(&error).unwrap();
        assert_eq!(refusal.kind(), RefusalKind::Turn);
        assert!(refusal.message().contains("controls"));
    }
}

#[tokio::test]
async fn test_tool_context_stays_separate_from_model_options() {
    use agent_framework_core::types::{ChatResponse, FunctionCall};
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let own = Arc::clone(&seen);
    let run = move |_: JsonMap, ctx: ToolContext| {
        let names: Vec<String> = ctx.values.all_json().keys().cloned().collect();
        own.lock().unwrap().push(names);
        async { "done" }
    };
    let schema = json!({"type": "object", "properties": {}});
    let look = Tool::with_schema("look", "Looks at the values.", schema, run);
    let call = Content::from(FunctionCall::new("c1", "look", "{}"));
    let calls = ChatResponse::from(Message::new(
        agent_framework_core::types::Role::ASSISTANT,
        vec![call],
    ));
    let client = FakeClient::new([calls]);
    let agent = ChatAgent::builder(client.clone()).name("model").tools(look);
    let executor = AgentExecutor::new(Arc::new(agent.build().unwrap()));
    let workflow = workflow(&executor.build().unwrap());

    let host = Host::new();
    let mut run = host.prepare(workflow, answer("one")).await.unwrap();
    let values = RunValues::new().with("ticket", "application");
    let turn = WorkflowTurn::input("hello".to_owned());
    let turn = turn.with_options(warm()).with_values(values);
    in_time(run.check_turn(turn)).await.unwrap();
    in_time(run.claim()).await.unwrap();
    let mut events = run.start(|run| run).await.unwrap();
    read::<serde_json::Value>(&mut events).await.unwrap();

    assert_eq!(*seen.lock().unwrap(), [["ticket"]]);
    let requests = client.requests();
    assert_eq!(requests[0].options.temperature, Some(0.6));
    assert!(requests.iter().all(|one| one.options.extra.is_empty()));
}

#[tokio::test]
async fn test_workflow_parser_can_supply_agent_options() {
    let client = FakeClient::default();
    let agent = ChatAgent::builder(client.clone()).name("model");
    let executor = AgentExecutor::new(Arc::new(agent.build().unwrap()));
    let workflow = workflow(&executor.build().unwrap());
    let host = Host::new();
    let mut run = host.prepare(workflow, answer("one")).await.unwrap();
    let options = ChatOptions {
        instructions: Some("developer".into()),
        ..ChatOptions::default()
    };
    let turn = WorkflowTurn::input("hello".to_owned()).with_options(options);
    in_time(run.check_turn(turn)).await.unwrap();
    in_time(run.claim()).await.unwrap();
    let mut events = run.start(|run| run).await.unwrap();
    read::<serde_json::Value>(&mut events).await.unwrap();

    let request = &client.requests()[0];
    let shown = format!("{:?}{:?}", request.options.instructions, request.messages);
    assert!(shown.contains("developer"), "{shown}");
    assert_eq!(request.options.store, None);
    // Nothing about the user goes to the model or to a server with tools.
    assert!(request.options.extra.is_empty());
}
