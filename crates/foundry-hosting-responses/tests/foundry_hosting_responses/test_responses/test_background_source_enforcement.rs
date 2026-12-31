//! Who does work in the background: the host or the service of the model.

use agent_framework_core::ChatOptions;
use agent_framework_foundry_hosting::{AgentSource, FoundryServer, ParsedAgentRequest};
use agent_framework_foundry_hosting_responses::{BackgroundSource, HistorySource, ResponsesHost};
use agent_framework_testkit::FakeClient;
use serde_json::{Value, json};

use crate::support::models::{chat, extra, kept, recording, shared, storing, with_options};
use crate::support::{Caller, host_of, local};

/// Asks for work and gives the last state of the answer.
async fn run(host: ResponsesHost, is_background: bool) -> Value {
    let caller = Caller::local(host);
    let more = json!({"store": true, "background": is_background});
    let reply = caller.say_with("hi", false, more).await;
    caller.until_done(&reply.id()).await
}

fn assert_failed(answer: &Value, text: &str, client: &FakeClient) {
    assert_eq!(answer["status"], "failed");
    let message = answer["error"]["message"].as_str().unwrap();
    assert!(message.contains(text), "{message}");
    assert_eq!(client.calls(), 0);
}

fn in_background(is_on: bool) -> ChatOptions {
    extra("background", is_on)
}

/// A host whose parser asks the service of the model for work in the background.
fn wishing(client: &FakeClient, history: HistorySource) -> ResponsesHost {
    let (host, _) = kept(chat(client).build().unwrap(), history);
    host.parse_input(|_| async {
        Ok(ParsedAgentRequest::new("hi").with_options(in_background(true)))
    })
}

#[test]
fn test_host_managed_rejects_default_provider_background_at_construction() {
    for history in [HistorySource::Host, HistorySource::Agent] {
        let options = ChatOptions {
            store: Some(false),
            ..in_background(true)
        };
        let (host, _) = kept(with_options(&recording(), &options), history);
        let error = FoundryServer::from(local()).with(host).err().unwrap();
        for text in ["background_source='host_managed'", "default_options"] {
            assert!(error.message().contains(text), "{error}");
        }
    }
}

#[tokio::test]
async fn test_host_managed_factory_rejects_default_provider_background() {
    for is_background in [false, true] {
        let client = recording();
        let agent = with_options(&client, &in_background(true));
        let source = AgentSource::from_factory(move |_| std::future::ready(Ok(agent.clone())));
        let answer = run(host_of(source), is_background).await;
        assert_failed(&answer, "default_options", &client);
    }
}

#[tokio::test]
async fn test_host_managed_background_with_non_resumable_client_runs_in_host() {
    let client = recording();
    let answer = run(host_of(shared(chat(&client).build().unwrap())), true).await;
    assert_eq!(answer["status"], "completed");
    assert_eq!(client.calls(), 1);
    assert!(
        !client.requests()[0]
            .options
            .extra
            .contains_key("background")
    );
}

#[tokio::test]
async fn test_inference_service_foreground_rejects_default_provider_background() {
    let client = storing();
    let agent = with_options(&client, &in_background(true));
    let (host, _) = kept(agent, HistorySource::InferenceService);
    let host = host.background(BackgroundSource::InferenceService);
    let answer = run(host, false).await;
    assert_failed(
        &answer,
        "outer request is not a background request",
        &client,
    );
}

#[tokio::test]
async fn test_foreground_rejects_parse_input_provider_background() {
    let sources = [
        (HistorySource::Host, BackgroundSource::Host),
        (HistorySource::InferenceService, BackgroundSource::Host),
        (
            HistorySource::InferenceService,
            BackgroundSource::InferenceService,
        ),
    ];
    for (history, background) in sources {
        let client = storing();
        let answer = run(wishing(&client, history).background(background), false).await;
        assert_failed(&answer, "parse_input options", &client);
    }
}

#[tokio::test]
async fn test_host_managed_background_rejects_parse_input_provider_background() {
    let client = storing();
    let answer = run(wishing(&client, HistorySource::InferenceService), true).await;
    assert_failed(&answer, "background_source='host_managed'", &client);
}

#[tokio::test]
async fn test_foreground_allows_explicit_background_false() {
    let client = storing();
    let agent = with_options(&client, &in_background(false));
    let (host, _) = kept(agent, HistorySource::InferenceService);
    let answer = run(host.background(BackgroundSource::InferenceService), false).await;
    assert_eq!(answer["status"], "completed", "{answer}");
    assert_eq!(client.calls(), 1);
}

#[tokio::test]
async fn test_inference_service_background_rejects_unstored_request() {
    let client = storing();
    let (host, _) = kept(
        chat(&client).build().unwrap(),
        HistorySource::InferenceService,
    );
    let caller = Caller::local(host.background(BackgroundSource::InferenceService));
    let more = json!({"store": false, "background": true});
    let reply = caller.say_with("hi", false, more).await;
    assert_eq!(reply.status, 400);
    assert_eq!(client.calls(), 0);
}
