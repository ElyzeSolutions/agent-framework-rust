//! `FoundryChatClientTests.cs`: how a client is made, and what goes over the wire.

use std::sync::{Arc, Mutex};

use agent_framework_core::{AgentExt as _, ChatClient as _, ChatOptions, Session};
use agent_framework_foundry::FoundryChatClient;
use serde_json::{Value, json};

use crate::agents::{Script, answered, builder, named, reference};
use crate::foundry::{ENDPOINT, Tokens, given, own_mask, send};
use crate::requests::{Service, hello, open, run};

#[test]
fn mode1_responses_agent_stamps_foundry_provider_name() {
    let client = FoundryChatClient::builder().model("gpt-4o-mini");
    let client = client.project(given(&Service::new())).build().unwrap();
    assert_eq!(client.info().provider, "azure.ai.foundry");
    assert_eq!(client.info().model.as_deref(), Some("gpt-4o-mini"));
}

#[test]
fn mode1_responses_agent_throws_on_empty_model_id() {
    let client = FoundryChatClient::builder().model("");
    let client = client.project(given(&Service::new())).build();
    let error = client.unwrap_err();
    assert!(error.message().contains("Model is required"), "{error}");
}

#[test]
fn mode3_agent_endpoint_stamps_foundry_provider_name() {
    let client = named(&Service::new()).allow_preview(true).build().unwrap();
    assert_eq!(client.info().provider, "azure.ai.foundry");
    // The trace takes the name of the model from the answer then.
    assert_eq!(client.info().model, None);
}

#[test]
fn mode3_agent_endpoint_throws_on_null_credential() {
    let client = builder().agent_name("test-agent").allow_preview(true);
    let error = client.project_endpoint(ENDPOINT).build().unwrap_err();
    assert!(error.message().contains("credential"), "{error}");
}

#[test]
fn mode3_agent_endpoint_throws_on_null_endpoint() {
    let client = builder().agent_name("test-agent").allow_preview(true);
    let error = client.credential(Tokens::default()).build().unwrap_err();
    assert!(error.message().contains("endpoint"), "{error}");
}

#[test]
fn end_to_end_agent_reference_preserves_compatible_raw_options_async() {
    let service = Script::new([answered("a", json!({})), answered("b", json!({}))]);
    let agent = service.agent();
    let include = json!(["web_search_call.action.sources"]);
    let options = open(json!({"include": include}));
    let session = Session::new();
    run(async {
        for _ in 0..2 {
            let run = agent.run("Check availability").session(&session);
            run.options(options.clone()).await.unwrap();
        }
    });
    let bodies = service.bodies();
    assert_eq!(bodies.len(), 2);
    for body in bodies {
        assert_eq!(body["agent_reference"], reference());
        assert_eq!(body.get("model"), None);
        assert_eq!(body["include"], include);
    }
}

#[test]
fn end_to_end_agent_reference_uses_default_conversation_id_async() {
    let ids = ["resp_1", "resp_2"].map(|id| answered("a", json!({"id": id})));
    let service = Script::new(ids);
    let agent = service.agent();
    let session = Session::new();
    run(async {
        agent.run("Hello").session(&session).await.unwrap();
        agent.run("Follow up").session(&session).await.unwrap();
    });
    let [first, second] = <[_; 2]>::try_from(service.bodies()).unwrap();
    assert_eq!(first.get("previous_response_id"), None);
    assert_eq!(second["previous_response_id"], "resp_1");
    assert_eq!(session.service_id(), Some(json!("resp_2")));
}

/// Runs with this conversation in the options, and gives the body and the id that the session has then.
fn continued(id: &str, answer: Value) -> (Value, Option<Value>) {
    let service = Script::new([answered("a", answer)]);
    let session = Session::new();
    let options = ChatOptions {
        conversation_id: Some(id.into()),
        ..ChatOptions::default()
    };
    let agent = service.agent();
    let run_ = agent.run("Hello").session(&session).options(options);
    run(async { run_.await }).unwrap();
    (service.bodies().remove(0), session.service_id())
}

#[test]
fn end_to_end_agent_reference_uses_per_request_conversation_id_when_no_default_conversation_id_is_provided_async()
 {
    let answer = json!({"id": "resp_1", "conversation": {"id": "conv_12345"}});
    let (body, kept) = continued("conv_12345", answer);
    assert_eq!(body["conversation"], "conv_12345");
    assert_eq!(body.get("previous_response_id"), None);
    assert_eq!(kept, Some(json!("conv_12345")));
}

#[test]
fn end_to_end_agent_reference_uses_previous_response_id_when_conversation_is_not_prefixed_as_conv_async()
 {
    let (body, kept) = continued("resp_0888a", json!({"id": "resp_new"}));
    assert_eq!(body["previous_response_id"], "resp_0888a");
    assert_eq!(body.get("conversation"), None);
    assert_eq!(kept, Some(json!("resp_new")));
}

const AGENT: &str =
    "https://example.com/api/projects/myproj/agents/myagent/endpoint/protocols/openai";

#[test]
fn mode3_agent_endpoint_parses_agent_name_from_url() {
    let client = builder().agent_endpoint(AGENT);
    let client = client.project(given(&Service::new())).build().unwrap();
    assert_eq!(client.agent_name(), "myagent");
    assert!(client.is_preview());
}

#[test]
fn mode3_agent_endpoint_materialized_ai_project_client_targets_parsed_project_root() {
    let addresses = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&addresses);
    let service = Service::new();
    let transport = service.clone();
    let client = builder()
        .agent_endpoint(AGENT)
        .credential(Tokens::default())
        .usage(own_mask())
        .connect_with(move |address| {
            seen.lock().unwrap().push(address.to_owned());
            Ok(transport.clone())
        });
    let client = client.build().unwrap();
    let project = "https://example.com/api/projects/myproj";
    assert_eq!(client.project().endpoint(), Some(project));
    assert_eq!(*addresses.lock().unwrap(), [project]);
    send(&client, hello(ChatOptions::default())).unwrap();
    let path = "agents/myagent/endpoint/protocols/openai/responses?api-version=v1";
    assert_eq!(service.request().path, path);
}
