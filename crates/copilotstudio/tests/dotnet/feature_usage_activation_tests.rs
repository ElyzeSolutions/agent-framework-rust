use agent_framework_core::telemetry::FreshProcess;
use agent_framework_core::{AgentExt, Session};
use http::StatusCode;

use crate::service::Service;

/// The number is the one of Python: 63, not 56.
fn marked() -> String {
    format!("v1.{:x}", 1_u128 << 63)
}

fn failing() -> (Service, Session) {
    let service = Service::default().then_text(StatusCode::INTERNAL_SERVER_ERROR, "");
    let session = Session::new();
    session.set_service_id(Some("conversation-id".into()));
    (service, session)
}

#[tokio::test]
async fn run_async_when_client_fails_activates_copilot_studio_async() {
    let process = FreshProcess::start();
    let (service, session) = failing();
    let answer = service.agent().run("hello").session(&session).await;
    assert!(answer.is_err());
    assert_eq!(process.token(), Some(marked()));
}

#[tokio::test]
async fn run_streaming_async_is_cold_and_activates_copilot_studio_async() {
    let process = FreshProcess::start();
    let (service, session) = failing();
    let stream = service.agent().run("hello").session(&session).stream();
    assert_eq!(process.token(), None);
    assert!(stream.finish().await.is_err());
    assert_eq!(process.token(), Some(marked()));
}
