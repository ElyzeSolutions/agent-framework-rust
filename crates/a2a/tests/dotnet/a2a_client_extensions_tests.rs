//! An agent around a client of the program.

use agent_framework_a2a::A2AAgent;
use agent_framework_a2a::transport::{A2AClient, Transport};
use agent_framework_core::Agent as _;

use crate::remote::{Remote, done, in_time};

fn client(remote: &Remote) -> A2AClient<Box<dyn Transport>> {
    A2AClient::new(Box::new(remote.clone()))
}

#[tokio::test]
async fn as_ai_agent_without_options_returns_a2a_agent_with_default_properties() {
    let agent = || A2AAgent::builder().client(client(&Remote::default()));
    let (one, other) = (
        agent().build().await.unwrap(),
        agent().build().await.unwrap(),
    );
    assert_ne!(&*one.info().id, "");
    assert_ne!(one.info().id, other.info().id);
    assert_eq!(one.info().name, None);
    assert_eq!(one.info().description, None);
}

#[tokio::test]
async fn as_ai_agent_with_ia2a_client_exposes_client_via_get_service() {
    let remote = Remote::default();
    remote.set_task(Ok(done("task-1", &[])));
    let agent = A2AAgent::builder().client(client(&remote));
    let agent = agent.build().await.unwrap();
    let request = agent_framework_a2a::protocol::GetTaskRequest {
        id: "task-1".to_owned(),
        history_length: None,
        tenant: None,
    };
    let task = in_time(agent.client().get_task(&request)).await.unwrap();
    assert_eq!(task.id, "task-1");
    assert_eq!(remote.calls(), ["get"]);
}
