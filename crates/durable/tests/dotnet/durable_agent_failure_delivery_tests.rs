//! An agent that failed gives nothing to the steps after it.

use agent_framework_core::types::{AgentResponse, Error, ErrorKind};
use agent_framework_durable::backend::RunPhase;
use agent_framework_testkit::{FakeClient, Reply, in_time};
use agent_framework_workflows::{AgentExecutorResponse, Context, Executor, WorkflowBuilder};

use crate::bench::{Bench, End, Notes, Shop, node, single};

fn broken() -> FakeClient {
    let error = Error::new(ErrorKind::ChatClient, "a private text of the service");
    FakeClient::new([Reply::Broken(Vec::new(), error)])
}

#[tokio::test]
async fn dispatcher_does_not_return_successful_output_for_committed_failure_async() {
    let client = broken();
    let mut bench = Bench::new(move || single("alone", &node("agent", &client)));
    let turn = bench.run("alone", "root", "go".into()).await;
    assert!(matches!(&turn.end, Some(End::Failed(_))), "{turn:?}");
    assert!(!format!("{turn:?}").contains("private"), "{turn:?}");
    bench.same_after_restart("root", &turn).await;
}

#[tokio::test]
async fn runner_does_not_route_committed_failure_to_downstream_executor_async() {
    let (client, notes) = (broken(), Notes::default());
    let seen = notes.clone();
    let shop = Shop::new("failing", move || {
        let seen = seen.clone();
        let run = move |answer: AgentExecutorResponse, _: Context<(), String>| {
            let response: AgentResponse = answer.agent_response;
            seen.add(response.text());
            async { Ok(()) }
        };
        let (agent, next) = (
            node("agent", &client),
            Executor::function("downstream", run).unwrap(),
        );
        let build = WorkflowBuilder::new(&agent).name("failing");
        build.edge(&agent, &next).build().unwrap()
    });
    let run = shop.client.start("retry").await.unwrap();
    in_time(shop.client.outputs(&run)).await.unwrap_err();
    let phase = shop.client.phase(&run).await.unwrap();
    assert_eq!(phase, Some(RunPhase::Failed));
    assert_eq!(notes.all().len(), 0);
    shop.close().await;
}
