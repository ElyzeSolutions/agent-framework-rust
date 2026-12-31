//! `FeatureUsageActivationTests.cs`

use std::sync::Arc;

use agent_framework_core::telemetry::FreshProcess;
use agent_framework_core::{AgentContext, AgentInfo, RunRequest};

use crate::support::play::pass;
use crate::support::{Answers, Graph, USER, person, settings};

/// The number is the one of Python: 70, not 61. The client sets the mark, as in Python.
#[tokio::test]
async fn process_chat_content_async_activates_purview_feature_async() {
    let process = FreshProcess::start();
    let processor = Graph::new(Answers::default()).processor(&person(USER), settings());
    let chain = vec![Arc::new(processor.agent_middleware()) as _];
    let context = AgentContext::new(AgentInfo::default(), RunRequest::new("hello"));
    assert_eq!(process.token(), None);
    assert!(pass(chain, context, |_| ()).await.end.is_ok());
    assert_eq!(process.token(), Some(format!("v1.{:x}", 1_u128 << 70)));
}
