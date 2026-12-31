use std::sync::Arc;

use agent_framework_core::{AgentContext, AgentInfo, RunRequest};
use serde_json::Value;
use uuid::Uuid;

use crate::support::play::pass;
use crate::support::{Answers, Graph, PROCESS, USER, person, settings};

/// The middleware gives no id, and the processor makes one.
#[tokio::test]
async fn process_agent_content_async_generates_thread_id_when_not_provided_async() {
    let graph = Graph::new(Answers::default());
    let processor = graph.processor(&person(USER), settings());
    let chain = vec![Arc::new(processor.agent_middleware()) as _];
    let context = AgentContext::new(AgentInfo::default(), RunRequest::new("Test message"));
    let passed = pass(chain, context, |_| ()).await;
    assert!(passed.end.is_ok());
    let body: Value = serde_json::from_slice(&graph.requests(PROCESS)[0].body).unwrap();
    let entry = &body["contentToProcess"]["contentEntries"][0];
    let id = entry["correlationId"].as_str().unwrap();
    assert!(Uuid::parse_str(id.strip_suffix("@AF").unwrap()).is_ok());
}
