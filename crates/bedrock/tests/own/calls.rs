//! One call to the service.

use std::time::{Duration, Instant};

use agent_framework_bedrock::BedrockChatClient;
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{ChatClient as _, Environment, Values};

use crate::service::{Service, client_of, hello, in_time, says_hi, streamed, whole};

#[tokio::test]
async fn the_transport_learns_about_the_run() {
    let service = Service::json(says_hi());
    let builder = BedrockChatClient::builder().environment(Environment::empty());
    let builder = builder.model("test-model").timeout(Duration::from_secs(7));
    let client = builder.transport(service.clone()).build().unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut request = hello();
    request.call.run_id = "run_1".into();
    request.call.index = 3;
    request.call.deadline = Some(deadline);
    request.call.values = Values::new().with(7_u8);
    whole(&client, request).await.unwrap();
    let sent = service.requests().remove(0);
    assert_eq!(sent.headers["content-type"], "application/json");
    assert_eq!(sent.headers["accept"], "application/json");
    assert_eq!(sent.call.model.as_deref(), Some("test-model"));
    assert_eq!(sent.call.run_id.as_deref(), Some("run_1"));
    assert_eq!(sent.call.call_index, Some(3));
    assert_eq!(sent.call.deadline, Some(deadline));
    assert_eq!(sent.call.idle_timeout, Some(Duration::from_secs(7)));
    assert_eq!(sent.call.context.get(), Some(&7_u8));
    assert!(!sent.call.streamed);
}

/// The id of a model is one part of the path, whatever is in it.
#[tokio::test]
async fn a_model_cannot_leave_its_place_in_the_path() {
    for (model, path) in [
        ("a.b-v1:0", "model/a.b-v1%3A0/converse"),
        (
            "arn:aws:bedrock:x/y",
            "model/arn%3Aaws%3Abedrock%3Ax%2Fy/converse",
        ),
        ("../x?y#z", "model/..%2Fx%3Fy%23z/converse"),
    ] {
        let service = Service::json(says_hi());
        whole(&client_of(&service, model), hello()).await.unwrap();
        assert_eq!(service.requests()[0].path, path);
    }
    for model in [".", ".."] {
        let service = Service::json(says_hi());
        let error = whole(&client_of(&service, model), hello()).await;
        assert_eq!(error.unwrap_err().kind(), ErrorKind::InvalidValue);
        assert!(service.requests().is_empty());
    }
}

#[tokio::test]
async fn a_stream_that_nobody_reads_sends_nothing() {
    let service = Service::json(says_hi());
    drop(client_of(&service, "test-model").respond(hello()));
    assert!(service.requests().is_empty());
}

#[tokio::test]
async fn a_stopped_run_sends_nothing() {
    let service = Service::json(says_hi());
    let request = hello();
    request.call.stop.stop("closed");
    let error = streamed(&client_of(&service, "test-model"), request).await;
    assert_eq!(error.unwrap_err().kind(), ErrorKind::Cancelled);
    assert!(service.requests().is_empty());
}

#[tokio::test]
async fn many_calls_can_use_one_client() {
    let service = Service::json(says_hi());
    let client = client_of(&service, "test-model");
    let calls = (0..20).map(|_| whole(&client, hello()));
    let answers = in_time(futures_util::future::join_all(calls)).await;
    assert!(
        answers
            .iter()
            .all(|it| it.as_ref().unwrap().text() == "Bedrock says hi")
    );
    assert_eq!(service.requests().len(), 20);
}
