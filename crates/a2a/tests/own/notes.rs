//! What a host tells the agent.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::types::Result;
use agent_framework_core::{Agent as _, ContextProvider, HostNote, Session};

use crate::remote::Remote;

/// Counts what a host told.
struct Listener(Arc<AtomicUsize>);

impl ContextProvider for Listener {
    fn id(&self) -> &'static str {
        "listener"
    }

    fn note(&self, _: &Session, _: HostNote<'_>) -> Result<()> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

/// Labels for security are the state of a provider. They need to know which messages are old.
#[tokio::test]
async fn a_note_of_the_host_reaches_the_providers() {
    let count = Arc::new(AtomicUsize::new(0));
    let agent = Remote::default()
        .builder()
        .context_provider(Listener(Arc::clone(&count)));
    let agent = agent.build().await.unwrap();
    let note = HostNote::Closed(&["question"]);
    agent.note(&Session::new(), note).unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 1);
}
