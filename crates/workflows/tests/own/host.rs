//! What a host needs from a workflow: one for each request, a restore without a run, and options for the agents.

use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{ErrorKind, Message};
use agent_framework_core::{Agent, ChatOptions};
use agent_framework_testkit::{FakeClient, in_time};
use agent_framework_workflows::{
    AgentExecutor, CheckpointStorage, Context, Executor, InMemoryCheckpointStorage, SubWorkflow,
    Workflow, WorkflowBuilder,
};

fn counter(id: &str) -> Executor {
    let count = |message: i64, ctx: Context<(), i64>| async move {
        let sum = ctx.get_state::<i64>("sum")?.unwrap_or(0) + message;
        ctx.set_state("sum", sum)?;
        ctx.output(sum);
        Ok(())
    };
    Executor::function(id.to_owned(), count).unwrap()
}

fn workflow(start: &Executor) -> Workflow {
    WorkflowBuilder::new(start).name("host").build().unwrap()
}

fn refusal(workflow: &Workflow) -> String {
    let error = workflow.reserve().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    error.to_string()
}

#[test]
fn a_workflow_is_for_one_request() {
    let first = workflow(&counter("one"));
    first.reserve().unwrap();
    assert!(refusal(&first).contains("cannot share"));

    let shared = counter("shared");
    workflow(&shared).reserve().unwrap();
    assert!(refusal(&workflow(&shared)).contains("cannot share"));

    let inner = counter("inner");
    let wrap = || {
        let sub = SubWorkflow::new("sub", &workflow(&inner)).build().unwrap();
        workflow(&sub)
    };
    wrap().reserve().unwrap();
    assert!(refusal(&wrap()).contains("cannot share"));
}

#[tokio::test]
async fn a_used_workflow_and_one_with_a_storage_are_refused() {
    let used = workflow(&counter("one"));
    in_time(used.run(1_i64).into_future()).await.unwrap();
    assert!(refusal(&used).contains("freshly built"));

    let start = counter("one");
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let stored = WorkflowBuilder::new(&start).checkpoints(storage);
    assert!(refusal(&stored.build().unwrap()).contains("without a store"));
}

#[tokio::test]
async fn a_restored_workflow_takes_a_new_message() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let first = workflow(&counter("one"));
    let own: Arc<dyn CheckpointStorage> = Arc::<InMemoryCheckpointStorage>::clone(&storage);
    in_time(first.run(2_i64).storage(own).into_future())
        .await
        .unwrap();
    let id = first.last_checkpoint_id().unwrap();
    let count = storage.list_ids("host").await.unwrap().len();

    let second = workflow(&counter("one"));
    let saved = storage.load(&id).await.unwrap();
    in_time(second.restore(saved)).await.unwrap();
    assert_eq!(storage.list_ids("host").await.unwrap().len(), count);
    assert_eq!(second.last_checkpoint_id().as_deref(), Some(id.as_str()));

    let result = in_time(second.run(3_i64).into_future()).await.unwrap();
    assert_eq!(result.outputs::<i64>(), [5]);
}

#[tokio::test]
async fn the_options_of_a_run_reach_each_agent_one_time() {
    let (outer, inner) = (FakeClient::default(), FakeClient::default());
    let agent = |client: &FakeClient, name: &str| -> Arc<dyn Agent> {
        let own = ChatOptions {
            temperature: Some(0.2),
            ..ChatOptions::default()
        };
        let build = ChatAgent::builder(client.clone()).name(name).options(&own);
        Arc::new(build.build().unwrap())
    };
    let first = AgentExecutor::new(agent(&outer, "outer")).build().unwrap();
    let second = AgentExecutor::new(agent(&inner, "inner")).build().unwrap();
    let nested = SubWorkflow::new("sub", &workflow(&second)).build().unwrap();
    let build = WorkflowBuilder::new(&first).name("host");
    let all = build.edge(&first, &nested).build().unwrap();

    let run = all.run(vec![Message::user("hello")]).options(|id, agent| {
        assert_eq!(agent.info().name.as_deref(), Some(id));
        ChatOptions {
            temperature: Some(0.6),
            store: (id == "inner").then_some(false),
            ..ChatOptions::default()
        }
    });
    in_time(run.into_future()).await.unwrap();
    in_time(all.run(vec![Message::user("again")]).into_future())
        .await
        .unwrap();

    let seen = |client: &FakeClient| -> Vec<(Option<f64>, Option<bool>)> {
        let requests = client.requests();
        let options = requests.iter().map(|request| &request.options);
        options.map(|one| (one.temperature, one.store)).collect()
    };
    assert_eq!(seen(&outer), [(Some(0.6), None), (Some(0.2), None)]);
    assert_eq!(seen(&inner), [(Some(0.6), Some(false)), (Some(0.2), None)]);
}
