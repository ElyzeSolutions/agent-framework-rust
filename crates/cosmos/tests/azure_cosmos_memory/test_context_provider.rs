//! `azure-cosmos-memory/tests/test_context_provider.py`

mod after_run;
mod before_run;
mod construction;
mod life;

use std::sync::Arc;

use agent_framework_core::Session;

use crate::recorder::Recorder;

/// The session of most tests, and a service with these answers.
fn session() -> Session {
    Session::with_id("test-session")
}

fn service(change: impl FnOnce(&mut Recorder)) -> Arc<Recorder> {
    let mut recorder = Recorder::default();
    change(&mut recorder);
    Arc::new(recorder)
}
