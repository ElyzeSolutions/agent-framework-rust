//! A scheduler that takes a question and never answers.

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;
use agent_framework_durable::backend::EntitySignal;
use agent_framework_durable::durabletask::EntityId;
use agent_framework_durable::{DurableClient, Polling};

use super::*;

struct Silent;

fn never<T: Send + 'static>() -> BoxFuture<'static, Result<T>> {
    Box::pin(std::future::pending())
}

impl Backend for Silent {
    fn signal(&self, _: EntitySignal) -> BoxFuture<'_, Result<()>> {
        never()
    }
    fn entity<'a>(&'a self, _: &'a EntityId) -> BoxFuture<'a, Result<Option<String>>> {
        never()
    }
    fn start(&self, _: RunStart) -> BoxFuture<'_, Result<()>> {
        never()
    }
    fn run<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<Option<OrchestrationInfo>>> {
        never()
    }
    fn raise<'a>(&'a self, _: &'a str, _: &'a str, _: Option<Value>) -> BoxFuture<'a, Result<()>> {
        never()
    }
    fn terminate<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<()>> {
        never()
    }
    fn purge<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<bool>> {
        never()
    }
}

#[tokio::test(start_paused = true)]
async fn a_client_does_not_wait_for_ever() {
    let polling = Polling::every(Duration::from_millis(5), 2);
    let agent = DurableClient::new(Silent).with_polling(polling);
    let agent = agent.agent("clerk").unwrap();
    let address = agent.create_session().address().unwrap().unwrap();
    let run = agent.decided_handle(address.clone(), "t").unwrap();
    let wait = tokio::time::timeout(Duration::from_mins(1), run.wait(None));
    let error = wait.await.unwrap().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::TimedOut);
    let turn = agent.handle(address, "t").unwrap();
    let answer = tokio::time::timeout(Duration::from_mins(1), turn.answer());
    let answer = json!(answer.await.unwrap().response).to_string();
    assert!(answer.contains("response_timeout"), "{answer}");
}
