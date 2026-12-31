//! The order of the middleware of an agent, of a run and of a provider.

use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Message, Result};
use agent_framework_core::{
    AgentExt, BoxFuture, ChatContext, ContextProvider, MiddlewareSet, Turn, from_fn,
};
use agent_framework_testkit::{FakeClient, in_time};

#[tokio::test]
async fn a_middleware_of_the_run_works_around_the_one_of_a_provider() {
    struct Marks(Arc<Mutex<Vec<&'static str>>>);

    fn mark(
        name: &'static str,
        list: &Arc<Mutex<Vec<&'static str>>>,
    ) -> impl agent_framework_core::Middleware<ChatContext> + use<> {
        let list = Arc::clone(list);
        from_fn(move |context: &mut ChatContext, next| {
            list.lock().unwrap().push(name);
            Box::pin(async move { next.run(context).await })
        })
    }

    impl ContextProvider for Marks {
        fn id(&self) -> &'static str {
            "marks"
        }

        fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
            turn.add_chat_middleware(mark("provider", &self.0));
            Box::pin(std::future::ready(Ok(())))
        }
    }

    let list = Arc::default();
    let mut of_agent = MiddlewareSet::default();
    of_agent.chat.push(Arc::new(mark("agent", &list)));
    let mut of_run = MiddlewareSet::default();
    of_run.chat.push(Arc::new(mark("run", &list)));
    let agent = ChatAgent::builder(FakeClient::default()).middleware(of_agent);
    let agent = agent.provider(Marks(Arc::clone(&list))).build().unwrap();
    in_time(agent.run(Message::user("Hello")).middleware(of_run))
        .await
        .unwrap();
    assert_eq!(*list.lock().unwrap(), ["agent", "run", "provider"]);
}
