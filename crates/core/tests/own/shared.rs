//! An agent behind a pointer is still this agent.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::types::{AgentResponse, Error, ErrorKind};
use agent_framework_core::{
    Agent, AgentInfo, BoxFuture, ContextProvider, FinishedTurn, Session, Values,
};
use agent_framework_testkit::{check_passes_on, in_time};

#[test]
fn a_pointer_to_an_agent_hides_nothing() {
    check_passes_on(|agent| agent);
    check_passes_on(|agent| -> Box<dyn Agent> { Box::new(agent) });
    check_passes_on(Arc::new);
}

/// Counts the failed runs that it hears of.
struct Listener(Arc<AtomicUsize>);

impl ContextProvider for Listener {
    fn id(&self) -> &'static str {
        "listener"
    }

    fn run_failed<'a>(&'a self, _: &'a FinishedTurn, _: &'a Error) -> BoxFuture<'a, ()> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(std::future::ready(()))
    }
}

async fn fail(provider: impl ContextProvider) {
    let turn = FinishedTurn {
        agent: AgentInfo::default(),
        session: Session::new(),
        values: Values::new(),
        context: Vec::new(),
        input: Vec::new(),
        answer: AgentResponse::default(),
    };
    let error = Error::new(ErrorKind::Agent, "no");
    in_time(provider.run_failed(&turn, &error)).await;
}

#[tokio::test]
async fn a_provider_behind_a_pointer_hears_of_a_failed_run() {
    let heard = Arc::new(AtomicUsize::new(0));
    fail(Arc::new(Listener(Arc::clone(&heard)))).await;
    fail(Box::new(Listener(Arc::clone(&heard)))).await;
    assert_eq!(heard.load(Ordering::SeqCst), 2);
}
