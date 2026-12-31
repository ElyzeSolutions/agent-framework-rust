//! An agent that wants to work in the background.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_foundry_hosting::AgentSource;
use agent_framework_foundry_hosting_invocations::{InvocationRequest, InvocationsHost};

use super::test_init::background_agent;
use crate::support::Caller;
use crate::support::sessions::Sessions;

#[tokio::test]
async fn test_rejects_factory_agent_background_default_before_dispatch() {
    for is_stream in [false, true] {
        let (_, client) = background_agent(true);
        let created = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&created);
        let source = AgentSource::from_factory(move |_: Arc<InvocationRequest>| {
            count.fetch_add(1, Ordering::SeqCst);
            async { Ok(background_agent(true).0) }
        });
        let sessions = Sessions::default();
        let host = InvocationsHost::new(source).sessions(Arc::new(sessions.clone()));
        let reply = Caller::local(host).say("hello", is_stream).await;
        // The setup is wrong, and the text names the setting to change.
        reply.assert_failure(
            500,
            "request_preparation_failed",
            "Invocations agent hosting does not support background execution; remove `background: true` from the agent's options.",
        );
        assert!(!is_stream || reply.events().len() == 1);
        assert_eq!(created.load(Ordering::SeqCst), 1);
        assert_eq!(client.calls(), 0);
        assert_eq!(sessions.contexts().len(), 0);
    }
}
