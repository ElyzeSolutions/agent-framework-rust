//! A request that was sent, and its answer.

use agent_framework_durable::{AgentSessionId, DurableRunRequest};
use agent_framework_testkit::in_time;

use crate::desk::Desk;

const BLANK: [&str; 3] = ["", " ", "\t\n"];

#[tokio::test]
async fn client_rejects_invalid_correlation_before_signalling_async() {
    let desk = Desk::new();
    let agent = desk.agent();
    let good = DurableRunRequest::new("go", "c1").unwrap();
    for id in BLANK {
        assert!(DurableRunRequest::new("go", id).is_err());
        let request = DurableRunRequest {
            correlation_id: id.to_owned(),
            ..good.clone()
        };
        assert!(agent.start(&request, None).await.is_err());
    }
    // This one is the first that arrives.
    let answer = in_time(agent.ask(&good, None)).await.unwrap();
    assert_eq!(answer.response.text(), "done");
    assert_eq!(desk.model.calls(), 1);
}

#[tokio::test]
async fn handle_rejects_invalid_correlation_before_polling() {
    let desk = Desk::new();
    for id in BLANK {
        let address = AgentSessionId::new("writer", "k");
        assert!(desk.agent().handle(address, id).is_err());
    }
}
