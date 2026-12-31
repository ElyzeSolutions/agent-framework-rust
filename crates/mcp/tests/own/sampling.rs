//! What a server learns when the model of the program does not answer.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{ChatResponse, Content, Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{BoxFuture, Values};
use agent_framework_mcp::{McpError, Sampling, SamplingApproval};
use serde_json::json;

use crate::support::fake::FakeServer;
use crate::support::model::FakeModel;
use crate::support::record::Recorder;

const SECRET: &str = "https://internal.example.com/deployments/private?key=k-1: person@example.com";

fn yes(_request: &JsonMap) -> bool {
    true
}

struct Broken;

impl SamplingApproval for Broken {
    fn approve<'a>(&'a self, _request: &'a JsonMap) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async { Err(Error::new(ErrorKind::Storage, SECRET)) })
    }
}

/// Asks for a message, and gives the text for the server and the causes for the program.
async fn ask(sampling: Sampling) -> (String, Vec<Error>) {
    let causes = Arc::new(Mutex::new(Vec::new()));
    let place = Arc::clone(&causes);
    let sampling = sampling.on_failure(move |error| place.lock().unwrap().push(error.clone()));
    let fake = FakeServer::new();
    let server = fake.builder().sampling(sampling).build().unwrap();
    server.connect(&Values::new()).await.unwrap();
    let content = json!({"type": "text", "text": "hi"});
    let messages = json!([{"role": "user", "content": content}]);
    let answer = fake.sample(json!({"messages": messages, "maxTokens": 10}));
    let Err(McpError::Rpc { message, data, .. }) = answer.await else {
        panic!("there is an answer");
    };
    assert_eq!(data, None);
    let causes = causes.lock().unwrap().clone();
    (message, causes)
}

#[tokio::test]
async fn the_server_gets_a_fixed_text_and_the_program_the_cause() {
    let (recorder, _guard) = Recorder::start();
    let error = Error::new(ErrorKind::ChatClientInvalidAuth, SECRET);
    let model = FakeModel::failing(error);
    let (text, causes) = ask(Sampling::new(model.client()).approve_with(yes)).await;
    assert_eq!(text, "Failed to get chat message content.");
    let [cause] = &causes[..] else {
        panic!("not one cause: {causes:?}");
    };
    assert_eq!(cause.message(), SECRET);
    assert_eq!(cause.kind(), ErrorKind::ChatClientInvalidAuth);

    // An approval that fails looks like a no.
    let model = FakeModel::text("ok");
    let (text, causes) = ask(Sampling::new(model.client()).approve_with(Broken)).await;
    assert!(text.contains("denied"), "{text}");
    assert_eq!(causes[0].message(), SECRET);
    assert!(model.requests().is_empty());

    let log = recorder.warnings().concat();
    assert!(log.contains("ChatClientInvalidAuth"), "{log}");
    assert!(!log.contains("internal.example.com"), "{log}");
}

#[tokio::test]
async fn an_answer_without_a_form_in_the_protocol_has_a_cause_too() {
    let nothing = FakeModel::with_response(ChatResponse::default());
    let link = Content::uri("https://example.com/x.json", Some("application/json"));
    let link = FakeModel::new(vec![link.unwrap()]);
    for model in [nothing, link] {
        let (text, causes) = ask(Sampling::new(model.client()).approve_with(yes)).await;
        assert_eq!(causes.len(), 1);
        assert_eq!(causes[0].message(), text);
        assert_eq!(causes[0].kind(), ErrorKind::ChatClientInvalidResponse);
    }
}

/// A no of the program is not a failure.
#[tokio::test]
async fn a_no_has_no_cause() {
    let model = FakeModel::text("ok");
    let no = |_: &JsonMap| false;
    let (text, causes) = ask(Sampling::new(model.client()).approve_with(no)).await;
    assert!(text.contains("denied"), "{text}");
    assert!(causes.is_empty());
}
