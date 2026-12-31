//! The client below an agent with security labels.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{ContinuationToken, ErrorKind, JsonMap};
use agent_framework_core::{Agent as _, ChatOptions, Delivery, RunRequest, Session};
use agent_framework_security::SecureAgent;

use crate::requests::{Service, client_of};

#[tokio::test]
async fn test_fides_rejects_background_resume_without_authoritative_state() {
    for delivery in [Delivery::Whole, Delivery::Streamed] {
        let service = Service::new();
        let agent = ChatAgent::builder(client_of(&service)).provider(SecureAgent::default());
        let agent = agent.build().unwrap();
        let mut request = RunRequest::new("Resume");
        request.session = Some(Session::new());
        request.delivery = delivery;
        let token = JsonMap::from_iter([("response_id".into(), "resp_bg".into())]);
        request.options = ChatOptions {
            continuation_token: Some(ContinuationToken(token)),
            ..ChatOptions::default()
        };
        let error = agent.respond(request).finish().await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::MiddlewareFailure);
        assert!(
            error
                .to_string()
                .contains("authoritative FIDES context label")
        );
        assert_eq!(service.requests().len(), 0);
    }
}
