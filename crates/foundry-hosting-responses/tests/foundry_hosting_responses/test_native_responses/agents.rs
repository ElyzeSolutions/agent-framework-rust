//! Agents in a workflow, and the options of a turn for them.

use std::sync::Arc;

use agent_framework_core::types::{ChatResponse, Message, Result};
use agent_framework_core::{Agent, ChatOptions, ClientInfo, RunRequest};
use agent_framework_foundry_hosting::WorkflowTurn;
use agent_framework_foundry_hosting_responses::ResponsesRequest;
use agent_framework_testkit::{ActingAgent, FakeClient, Logs, Reply as Said};
use agent_framework_workflows::{AgentExecutor, Context, Executor, Workflow};
use serde_json::json;

use crate::support::flows::{Flows, broken, flow, text_turn, texts};
use crate::support::models::{extra, recording, store_options, storing_option, with_options};
use crate::support::{Reply, says};

const THREAD: &str = "private-service-id";

/// A workflow with one agent.
pub(super) fn model_flow(agent: &(impl Agent + Clone + 'static)) -> Workflow {
    let agent: Arc<dyn Agent> = Arc::new(agent.clone());
    flow(&AgentExecutor::new(agent).id("model").build().unwrap())
}

/// A model whose service keeps the messages, whatever the options say.
fn ignoring() -> FakeClient {
    let answer = |_: &agent_framework_core::ChatRequest| {
        let mut answer: ChatResponse = agent_framework_testkit::say("too much");
        answer.conversation_id = Some(THREAD.to_owned());
        answer
    };
    FakeClient::new([Said::decide(answer)]).with_info(ClientInfo {
        stores_by_default: true,
        ..ClientInfo::default()
    })
}

/// Takes some of the settings of the caller.
fn tuned_turn(request: &ResponsesRequest) -> Result<WorkflowTurn> {
    let asked = request.options()?;
    let options = ChatOptions {
        temperature: asked.temperature,
        max_tokens: asked.max_tokens,
        ..ChatOptions::default()
    };
    Ok(text_turn(request)?.with_options(options))
}

fn defaults() -> ChatOptions {
    ChatOptions {
        temperature: Some(0.2),
        ..storing_option(true)
    }
}

#[tokio::test]
async fn test_native_agent_executor_applies_options_without_mutating_defaults_or_double_keywords() {
    let client = recording();
    let agent = with_options(&client, &defaults());
    let own = agent.clone();
    let flows = Flows::new(move || model_flow(&own)).parse(tuned_turn);
    let caller = flows.caller();
    let more = json!({"temperature": 0.7, "max_output_tokens": 12});
    caller.send("one", more).await.complete();
    let more = json!({"temperature": 0.4, "store": false});
    caller.send("two", more).await.complete();
    assert_eq!(store_options(&client), [Some(false), Some(false)]);
    let requests = client.requests();
    let warm: Vec<_> = requests.iter().map(|it| it.options.temperature).collect();
    assert_eq!(warm, [Some(0.7), Some(0.4)]);
    assert_eq!(requests[0].options.max_tokens, Some(12));
    assert_eq!(requests[1].options.max_tokens, None);
    let own = agent.setup().unwrap().options;
    assert_eq!((own.temperature, own.store), (Some(0.2), Some(true)));
}

#[tokio::test]
async fn test_native_workflow_rejects_agent_default_provider_background() {
    let logs = Logs::start();
    for background in [false, true] {
        let client = recording();
        let agent = with_options(&client, &extra("background", true));
        let caller = Flows::new(move || model_flow(&agent)).caller();
        let reply = caller
            .send("hello", json!({"background": background}))
            .await;
        let answer = caller.0.until_done(&reply.id()).await;
        assert_eq!(answer["status"], "failed");
        assert_eq!(client.calls(), 0);
    }
    let lines = logs.texts();
    let is_it = |line: &&String| line.contains("failed during");
    assert_eq!(lines.iter().filter(is_it).count(), 2, "{lines:?}");
}

/// Runs an agent that the graph does not know.
fn registered(agent: Arc<dyn Agent>) -> Executor {
    let run = move |text: String, ctx: Context<(), Message>| {
        let agent = Arc::clone(&agent);
        async move {
            let request = RunRequest {
                options: ctx.agent_options(&*agent),
                values: ctx.values()?,
                ..RunRequest::new(text)
            };
            let answer = agent.respond(request).finish().await?;
            let last = answer.messages.last().cloned();
            ctx.output(last.ok_or_else(|| broken("no answer"))?);
            Ok(())
        }
    };
    Executor::function("registered_action", run).unwrap()
}

#[tokio::test]
async fn test_registry_backed_executor_gets_native_options_and_resource_lifecycle() {
    let client = recording();
    let agent = Arc::new(with_options(&client, &defaults()));
    let make = move || flow(&registered(Arc::clone(&agent) as Arc<dyn Agent>));
    let caller = Flows::new(make).parse(tuned_turn).caller();
    let reply = caller.send("hello", json!({"temperature": 0.7})).await;
    assert_eq!(texts(&reply.complete()), ["recorded"]);
    let options = &client.requests()[0].options;
    assert_eq!(options.temperature, Some(0.7));
    assert_eq!(options.store, Some(false));
}

#[tokio::test]
async fn test_request_owned_resources_stay_closed_when_pre_execution_preparation_fails() {
    for is_continuation in [false, true] {
        let agent = says("hi");
        let own = agent.clone();
        let flows = Flows::new(move || model_flow(&own));
        let mut more = json!({});
        let flows = if is_continuation {
            more["previous_response_id"] = json!(format!("caresp_{}", "0".repeat(50)));
            flows
        } else {
            flows.parse(|_| Err(broken("malformed typed input")))
        };
        let reply = flows.caller().send("hello", more).await;
        assert_eq!(reply.answer()["status"], "failed");
        assert!(!reply.body.contains("malformed typed input"));
        assert!(agent.requests().is_empty());
    }
}

fn assert_kept_inside(reply: &Reply, client: &FakeClient) {
    assert_eq!(reply.answer()["status"], "failed");
    assert_eq!(reply.answer()["output"], json!([]));
    assert!(!reply.body.contains(THREAD));
    assert!(!reply.body.contains("too much"));
    assert_eq!(store_options(client), [Some(false)]);
}

#[tokio::test]
async fn test_native_provider_that_ignores_store_false_cannot_commit_or_leak_token() {
    let client = ignoring();
    let agent = with_options(&client, &ChatOptions::default());
    let caller = Flows::new(move || model_flow(&agent)).caller();
    let reply = caller.send("one", json!({"store": false})).await;
    assert_kept_inside(&reply, &client);
}

#[tokio::test]
async fn test_raw_agent_private_continuation_violation_never_publishes_output() {
    for (store, stream) in [(false, false), (false, true), (true, false), (true, true)] {
        let client = ignoring();
        let agent = with_options(&client, &storing_option(false));
        let flows = Flows::new(move || model_flow(&agent));
        let more = json!({"store": store, "stream": stream});
        let reply = flows.caller().send("hello", more).await;
        assert_kept_inside(&reply, &client);
        let saved = flows.states.find("").await;
        assert!(!json!(saved).to_string().contains(THREAD));
    }
}

/// An agent that does not say who keeps its messages.
async fn assert_unknown_agent(more: serde_json::Value) {
    let agent = ActingAgent::saying("hi");
    let own = agent.clone();
    let flows = Flows::new(move || model_flow(&own)).parse(tuned_turn);
    let reply = flows.caller().send("one", more).await;
    assert_eq!(reply.answer()["status"], "failed");
    assert!(agent.requests().is_empty());
    assert!(flows.states.find("").await.is_empty());
}

#[tokio::test]
async fn test_bare_raw_agent_fails_before_dispatch_instead_of_pretending_to_apply_options() {
    assert_unknown_agent(json!({"temperature": 0.4})).await;
}

#[tokio::test]
async fn test_raw_agent_unverified_storage_defaults_fail_before_claim() {
    assert_unknown_agent(json!({})).await;
}

#[tokio::test]
async fn test_raw_agent_fresh_factory_matches_explicit_defaults() {
    for (store, stream) in [(false, false), (false, true), (true, false), (true, true)] {
        let client = recording();
        let own = client.clone();
        let flows = Flows::made_by(move |request| {
            let made = request.options().map(|asked| {
                let options = ChatOptions {
                    temperature: asked.temperature,
                    max_tokens: asked.max_tokens,
                    ..storing_option(false)
                };
                model_flow(&with_options(&own, &options))
            });
            Box::pin(std::future::ready(made))
        });
        let more = json!({
            "store": store, "stream": stream, "temperature": 0.6, "max_output_tokens": 9,
        });
        let reply = flows.caller().send("hello", more).await;
        assert_eq!(texts(&reply.complete()), ["recorded"]);
        let options = &client.requests()[0].options;
        assert_eq!(options.temperature, Some(0.6));
        assert_eq!(options.max_tokens, Some(9));
        assert_ne!(options.store, Some(true));
    }
}
