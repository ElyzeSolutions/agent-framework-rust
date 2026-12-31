//! `FoundryFeatureUsageActivationTests.cs`: when a feature counts as used.

use agent_framework_core::{
    AgentExt as _, ChatClient as _, ChatOptions, ContextProvider as _, Turn,
};
use agent_framework_foundry::{FoundryChatClient, FoundryEvals, FoundryMemory, FoundryProject};
use agent_framework_transport::usage::FeatureMask;
use futures_util::StreamExt as _;
use http::StatusCode;
use serde_json::json;

use crate::agents::builder;
use crate::evals::{evaluate, item};
use crate::foundry::{ENDPOINT, own, own_mask, send};
use crate::requests::{Service, hello, run};

#[test]
fn constructors_and_factories_do_not_mark_features() {
    let mask = own_mask();
    let project = own(&Service::new()).usage(mask).build().unwrap();
    let client = FoundryChatClient::builder().model("m").project(project);
    client.build().unwrap();
    let agent = builder().project(project_of(mask)).agent_name("test-agent");
    agent.build().unwrap().as_agent(|agent| agent).unwrap();
    let memory = FoundryMemory::builder().project(project_of(mask));
    memory.store("s").scope("u").build().unwrap();
    assert_eq!(mask.token(), None);
}

#[test]
fn foundry_memory_first_provider_hook_marks_feature_async() {
    let mask = own_mask();
    let memory = FoundryMemory::builder().project(project_of(mask));
    let memory = memory.store("s").scope("u").build().unwrap();
    let mut turn = Turn::default();
    let hook = memory.before_run(&mut turn);
    assert_eq!(mask.token(), None);
    run(hook).unwrap();
    assert_eq!(mask.token().as_deref(), Some("v1.4000000000000"));
}

fn project_of(mask: &'static FeatureMask) -> FoundryProject {
    own(&Service::new()).usage(mask).build().unwrap()
}

#[test]
fn hosted_endpoint_response_clients_use_same_route_async() {
    let service = Service::new();
    let client = builder().project(own(&service).build().unwrap());
    let client = client.agent_name("test-agent").allow_preview(true);
    let client = client.build().unwrap();
    send(&client, hello(ChatOptions::default())).unwrap();
    let agent = client.as_agent(|agent| agent).unwrap();
    run(async { agent.run("Hello").await }).unwrap();
    assert_eq!(client.project().endpoint(), Some(ENDPOINT));
    let route = "agents/test-agent/endpoint/protocols/openai/responses?api-version=v1";
    let urls: Vec<_> = service
        .requests()
        .iter()
        .map(|it| it.path.clone())
        .collect();
    assert_eq!(urls, [route, route]);
}

/// Python marks only the agent. .NET marks the chat client too.
#[test]
fn foundry_agent_execution_marks_agent_and_chat_client_on_current_request_async() {
    let mask = own_mask();
    let service = Service::new();
    let project = own(&service).usage(mask).build().unwrap();
    let client = builder().project(project).agent_name("test-agent");
    let agent = client.build().unwrap().as_agent(|agent| agent).unwrap();
    run(async { agent.run("Hello").await }).unwrap();
    assert_eq!(mask.token().as_deref(), Some("v1.2000000000000"));
    let request = service.request();
    let user_agent = request.headers["user-agent"].to_str().unwrap();
    assert!(
        user_agent.ends_with("(feat=v1.2000000000000)"),
        "{user_agent}"
    );
}

#[test]
fn foundry_chat_client_streaming_marks_at_enumeration_async() {
    let mask = own_mask();
    let project = own(&Service::new()).usage(mask).build().unwrap();
    let client = FoundryChatClient::builder().model("m").project(project);
    let client = client.build().unwrap();
    run(async {
        let mut stream = client.respond(hello(ChatOptions::default()));
        assert_eq!(mask.token(), None);
        // The body is no stream of events. Only the way of the request counts here.
        let _ = stream.next().await;
    });
    assert_eq!(mask.token().as_deref(), Some("v1.1000000000000"));
}

#[test]
fn foundry_evals_first_evaluation_marks_feature_async() {
    let mask = own_mask();
    let service = Service::with(StatusCode::INTERNAL_SERVER_ERROR, &json!({}));
    let project = own(&service).usage(mask).build().unwrap();
    let evals = FoundryEvals::builder()
        .project(project)
        .model("gpt-4o-mini");
    let evals = evals.build().unwrap();
    assert_eq!(mask.token(), None);
    evaluate(&evals, &[item()]).unwrap_err();
    assert_eq!(mask.token().as_deref(), Some("v1.10000000000000"));
}
