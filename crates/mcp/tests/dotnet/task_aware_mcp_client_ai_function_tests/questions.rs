//! A task that asks something. The .NET tests ask for a form of the person; this crate has no form, so the task asks for a message of
//! the model here.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{BoxFuture, Values};
use agent_framework_mcp::{McpError, McpServerBuilder, Sampling, SamplingApproval, TaskOptions};
use serde_json::{Value, json};

use super::{call, completed, fails, server, state, with};
use crate::kit::{INTERNAL, code, settle};
use crate::support::fake::{FakeServer, text_result};
use crate::support::gate::Gate;
use crate::support::model::FakeModel;
use crate::support::text;

/// The state of a task that asks the questions with these names.
fn asks<const N: usize>(names: [&str; N]) -> Value {
    let block = json!({"type": "text", "text": "Is it right?"});
    let params = json!({"messages": [{"role": "user", "content": block}], "maxTokens": 10});
    let question = json!({"method": "sampling/createMessage", "params": params});
    let questions: JsonMap = names
        .iter()
        .map(|name| ((*name).to_owned(), question.clone()))
        .collect();
    with(state("input_required"), "inputRequests", json!(questions))
}

/// A server that may ask this model.
fn with_model(fake: &FakeServer, model: &FakeModel) -> McpServerBuilder {
    let sampling = Sampling::new(model.client()).approve_with(|_: &JsonMap| true);
    fake.builder().sampling(sampling)
}

#[tokio::test(start_paused = true)]
async fn invoke_async_input_required_dispatches_client_handler_async() {
    let fake = server().on("tasks/get", |_| Ok(completed(text_result("accepted"))));
    fake.next("tasks/get", Ok(asks(["confirm"])));
    let model = FakeModel::text("yes");
    let result = call(with_model(&fake, &model)).await.unwrap();
    assert_eq!(text(&result), "accepted");
    assert_eq!((model.requests().len(), fake.count("tasks/update")), (1, 1));
    let update = fake.last("tasks/update");
    assert_eq!(update["taskId"], "task-1");
    let answer = &update["inputResponses"]["confirm"]["content"]["text"];
    assert_eq!(answer, "yes");
}

/// Waits at the door before it says yes.
struct Slow(Gate);

impl SamplingApproval for Slow {
    fn approve<'a>(&'a self, _request: &'a JsonMap) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async {
            self.0.pass().await;
            Ok(true)
        })
    }
}

#[tokio::test]
async fn invoke_async_local_cancellation_during_input_cancels_remote_task_async() {
    let fake = server().on("tasks/get", |_| Ok(asks(["confirm"])));
    let gate = Gate::new();
    let sampling = Sampling::new(FakeModel::text("yes").client()).approve_with(Slow(gate.clone()));
    let server = fake.builder().sampling(sampling).build().unwrap();
    let work = tokio::spawn(async move {
        let values = Values::new();
        server.call_tool("task-tool", JsonMap::new(), &values).await
    });
    gate.arrival().await;
    work.abort();
    assert!(work.await.unwrap_err().is_cancelled());
    settle().await;
    let calls = (fake.count("tasks/update"), fake.count("tasks/cancel"));
    assert_eq!(calls, (0, 1));
}

#[tokio::test(start_paused = true)]
async fn invoke_async_input_handler_failure_cancels_remote_task_async() {
    let fake = server().on("tasks/get", |_| Ok(asks(["confirm"])));
    let failure = Error::new(ErrorKind::InvalidValue, "the model failed");
    let builder = with_model(&fake, &FakeModel::failing(failure));
    let error = fails(&fake, builder, 1).await;
    assert!(error.message().contains("the model failed"), "{error}");
    assert_eq!(fake.count("tasks/update"), 0);
}

#[tokio::test(start_paused = true)]
async fn invoke_async_update_task_failure_cancels_remote_task_and_preserves_protocol_exception_async()
 {
    let fake = server()
        .on("tasks/get", |_| Ok(asks(["confirm"])))
        .on("tasks/update", |_| {
            Err(McpError::rpc(INTERNAL, "An error occurred."))
        });
    let builder = with_model(&fake, &FakeModel::text("yes"));
    let error = fails(&fake, builder, 1).await;
    assert_eq!(code(&error), Some(INTERNAL));
    assert!(error.message().contains("An error occurred."), "{error}");
}

#[tokio::test(start_paused = true)]
async fn invoke_async_stuck_input_required_cancels_remote_task_async() {
    let fake = server().on("tasks/get", |_| Ok(asks(["confirm"])));
    let model = FakeModel::text("yes");
    let options = TaskOptions {
        max_stuck_polls: 2,
        ..TaskOptions::default()
    };
    let error = fails(&fake, with_model(&fake, &model).tasks(options), 1).await;
    assert!(error.message().contains("2 consecutive polls"), "{error}");
    let calls = (model.requests().len(), fake.count("tasks/get"));
    assert_eq!(calls, (1, 3));
}

/// A task that asks one more question with each poll, until it asked this many.
fn asks_again(count: usize) -> FakeServer {
    let polls = Arc::new(AtomicUsize::new(0));
    server().on("tasks/get", move |_| {
        let poll = polls.fetch_add(1, Ordering::SeqCst);
        Ok(if poll < count {
            asks([&format!("question-{poll}")])
        } else {
            completed(text_result("completed"))
        })
    })
}

fn at_most_two() -> TaskOptions {
    TaskOptions {
        max_questions: 2,
        ..TaskOptions::default()
    }
}

#[tokio::test(start_paused = true)]
async fn invoke_async_input_requests_at_limit_completes_async() {
    let (fake, model) = (asks_again(2), FakeModel::text("yes"));
    let builder = with_model(&fake, &model).tasks(at_most_two());
    assert_eq!(text(&call(builder).await.unwrap()), "completed");
    let calls = (model.requests().len(), fake.count("tasks/cancel"));
    assert_eq!(calls, (2, 0));
}

#[tokio::test(start_paused = true)]
async fn invoke_async_input_request_limit_exceeded_cancels_before_dispatch_async() {
    let (fake, model) = (asks_again(3), FakeModel::text("yes"));
    let builder = with_model(&fake, &model).tasks(at_most_two());
    let error = fails(&fake, builder, 1).await;
    let expected = "limit of 2 unique input requests";
    assert!(error.message().contains(expected), "{error}");
    assert_eq!(model.requests().len(), 2);
}
