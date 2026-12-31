//! `FeatureUsageActivationTests.cs` of the project for `OpenAI`

use agent_framework_core::telemetry::{FreshProcess, feature_token};
use agent_framework_core::{ChatClient, ChatOptions, Settings};

use crate::requests::{Service, client_of, hello, run, send, whole};

const OPENAI: &str = "v1.100000000000000";

#[test]
fn non_streaming_execution_marks_open_ai_feature_usage_async() {
    let process = FreshProcess::start();
    let client = client_of(&Service::new());
    assert_eq!(process.token(), None);
    send(&client, whole(hello(ChatOptions::default()))).unwrap();
    assert_eq!(process.token().as_deref(), Some(OPENAI));
}

#[test]
fn streaming_execution_is_cold_and_marks_open_ai_feature_usage_async() {
    let process = FreshProcess::start();
    let service = Service::new();
    let stream = client_of(&service).respond(hello(ChatOptions::default()));
    assert_eq!(service.requests().len(), 0);
    assert_eq!(process.token(), None);
    // The answer of this service is no stream. The request went out, and only that counts.
    let _ = run(stream.finish());
    assert_eq!(service.requests().len(), 1);
    assert_eq!(feature_token(&Settings::default()).as_deref(), Some(OPENAI));
}
