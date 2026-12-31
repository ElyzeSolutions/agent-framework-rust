//! A middleware that takes the rest of its chain with it.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::types::AgentResponse;
use agent_framework_core::{
    AgentContext, AgentInfo, AgentStream, Endpoint, Middleware, MiddlewareFuture, Next, RunRequest,
    from_fn,
};

/// Counts how often it runs.
#[derive(Clone, Default)]
struct End {
    calls: Arc<AtomicUsize>,
    is_shared: bool,
}

impl Endpoint<AgentContext> for End {
    fn call<'a>(&'a self, context: &'a mut AgentContext) -> MiddlewareFuture<'a, AgentContext> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        context.reply = Some(AgentStream::from_response(AgentResponse::default()));
        Box::pin(std::future::ready(Ok(())))
    }

    fn shared(&self) -> Option<Arc<dyn Endpoint<AgentContext>>> {
        self.is_shared
            .then(|| Arc::new(self.clone()) as Arc<dyn Endpoint<AgentContext>>)
    }
}

fn context() -> AgentContext {
    AgentContext::new(AgentInfo::default(), RunRequest::default())
}

#[tokio::test]
async fn the_rest_of_a_chain_runs_again_after_the_call_ended() {
    let end = End {
        is_shared: true,
        ..End::default()
    };
    let inner = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&inner);
    let counts = from_fn(move |context: &mut AgentContext, next| {
        seen.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move { next.run(context).await })
    });
    let detached = {
        let chain: Vec<Arc<dyn Middleware<AgentContext>>> = vec![Arc::new(counts)];
        Next::new(&chain, &end).detach().unwrap()
    };
    let work = tokio::spawn(async move {
        for _ in 0..2 {
            detached.next().run(&mut context()).await.unwrap();
        }
    });
    work.await.unwrap();
    assert_eq!(inner.load(Ordering::SeqCst), 2);
    assert_eq!(end.calls.load(Ordering::SeqCst), 2);
}

#[test]
fn a_stage_that_works_only_in_its_place_does_not_go_with_it() {
    assert!(Next::new(&[], &End::default()).detach().is_none());
}
