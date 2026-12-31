//! `test_types.py`: the test of the streams that needs a whole agent. The others are in the crates `types` and `core`.

mod test_response_stream_cleanup_hooks {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use agent_framework_agent::ChatAgent;
    use agent_framework_core::types::{
        AgentResponse, AgentResponseUpdate, Error, ErrorKind, Result,
    };
    use agent_framework_core::{
        Agent as _, AgentContext, BoxFuture, ContextProvider, FinishedTurn, MiddlewareSet,
        RunRequest, Session, StreamWatch, from_fn,
    };
    use agent_framework_testkit::{FakeClient, in_time, saved_history, update};
    use futures_util::StreamExt as _;

    /// Counts the runs that ended well.
    struct Recorder(Arc<AtomicUsize>);

    impl ContextProvider for Recorder {
        fn id(&self) -> &'static str {
            "recorder"
        }

        fn after_run<'a>(&'a self, _: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Box::pin(std::future::ready(Ok(())))
        }
    }

    /// Fails at the first update.
    struct Fails(ErrorKind);

    impl StreamWatch<AgentResponseUpdate, AgentResponse> for Fails {
        fn update(&mut self, _: AgentResponseUpdate) -> BoxFuture<'_, Result<AgentResponseUpdate>> {
            let error = Error::new(self.0, "hook failed");
            Box::pin(std::future::ready(Err(error)))
        }
    }

    #[tokio::test]
    async fn test_outer_stream_error_skips_after_run_with_agent_middleware() {
        for kind in [ErrorKind::Other, ErrorKind::Cancelled] {
            for is_held in [false, true] {
                let parts = ["part0 ", "part1 ", "part2 "].map(|part| update(vec![part.into()]));
                let client = FakeClient::new([parts.to_vec()]);
                let passes = from_fn(|context: &mut AgentContext, next| {
                    Box::pin(async move { next.run(context).await })
                });
                let mut middleware = MiddlewareSet::default();
                middleware.agent.push(Arc::new(passes));
                let ends = Arc::new(AtomicUsize::new(0));
                let agent = ChatAgent::builder(client.clone()).middleware(middleware);
                let agent = agent.provider(Recorder(Arc::clone(&ends))).build().unwrap();
                let session = Session::new();
                let request = RunRequest {
                    session: Some(session.clone()),
                    ..RunRequest::new("hi")
                };
                let mut stream = agent.respond(request).watch(Fails(kind));
                if is_held {
                    stream = stream.hold(|_| Ok(()));
                }
                let read: Vec<_> = in_time(stream.by_ref().collect::<Vec<_>>()).await;
                let [Err(error)] = &read[..] else {
                    panic!("only the error: {read:?}");
                };
                assert_eq!(error.kind(), kind);
                drop(stream);
                assert_eq!(client.calls(), 1);
                assert_eq!(ends.load(Ordering::SeqCst), 0);
                assert_eq!(saved_history(&session), []);
            }
        }
    }
}
