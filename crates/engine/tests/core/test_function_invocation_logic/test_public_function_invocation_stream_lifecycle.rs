//! What happens to the request to the model when the reader closes, drops or breaks the stream.
//!
//! The Python tests run some cases also through an agent. The cases here use the loop.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Content, Error, ErrorKind, Result,
};
use agent_framework_core::{
    BoxFuture, ChatClient, ChatRequest, ChatStream, ClientInfo, Delivery, Session, StreamWatch,
    Tool, ToolMode, keys,
};
use agent_framework_engine::{LoopAnswer, LoopStream};
use agent_framework_testkit::{
    FakeClient, Play, Reply, in_time, kinds, options, results, tool, update,
};
use futures_util::StreamExt as _;
use serde_json::json;
use tokio::sync::Notify;

type Fault = fn() -> Error;

/// A client whose requests need a cleanup. The cleanup can fail.
#[derive(Clone)]
struct Client {
    fake: FakeClient,
    /// The number of each request that ended in order.
    cleaned: Arc<Mutex<Vec<usize>>>,
    /// The cleanup fails with this error.
    close_error: Option<Fault>,
    /// The final answer cannot be made.
    final_error: Option<Fault>,
}

impl Client {
    fn new<R: Into<Reply>>(replies: impl IntoIterator<Item = R>) -> Self {
        Self {
            fake: FakeClient::new(replies),
            cleaned: Arc::default(),
            close_error: None,
            final_error: None,
        }
    }

    fn cleaned(&self) -> Vec<usize> {
        self.cleaned.lock().unwrap().clone()
    }

    /// Opens a run. With `model_calls` = 0, the run before the pause has used all model calls.
    fn open(&self, tools: &[Tool], model_calls: u32) -> LoopStream {
        let session = Session::new();
        if model_calls == 0 {
            session.set(keys::BUDGET, json!({"attempt_count": 2}));
        }
        let play = Play::with_client(self.clone(), options(tools)).session(&session);
        play.open(Delivery::Streamed).unwrap()
    }

    /// The tool choice of each request.
    fn choices(&self) -> Vec<ToolMode> {
        let requests = self.fake.requests();
        let choices = requests.iter().map(|request| {
            let choice = request.options.tool_choice.as_ref();
            choice.unwrap().mode()
        });
        choices.collect()
    }
}

impl ChatClient for Client {
    fn info(&self) -> &ClientInfo {
        self.fake.info()
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        let number = self.fake.calls();
        let final_error = self.final_error;
        let watch = Cleanup(self.clone(), number);
        let stream = self.fake.respond(request);
        let stream = stream.map_response(move |response| match final_error {
            Some(error) => Err(error()),
            None => Ok(response),
        });
        stream.watch(watch)
    }
}

struct Cleanup(Client, usize);

impl StreamWatch<ChatResponseUpdate, ChatResponse> for Cleanup {
    fn end(&mut self, end: Result<ChatResponse>) -> BoxFuture<'_, Result<ChatResponse>> {
        let Self(client, number) = self;
        client.cleaned.lock().unwrap().push(*number);
        let end = match (client.close_error, end) {
            (Some(error), Ok(_)) => Err(error()),
            (Some(error), Err(first)) if first.kind() == ErrorKind::Cancelled => Err(error()),
            (_, end) => end,
        };
        Box::pin(std::future::ready(end))
    }
}

/// A watch around the whole run that fails at the first update.
struct FailingWatch(Fault);

impl StreamWatch<ChatResponseUpdate, LoopAnswer> for FailingWatch {
    fn update(&mut self, _: ChatResponseUpdate) -> BoxFuture<'_, Result<ChatResponseUpdate>> {
        Box::pin(std::future::ready(Err(self.0())))
    }
}

/// Marks an error, so that a test knows it again.
#[derive(Debug)]
struct Marker(&'static str);

impl std::fmt::Display for Marker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Marker {}

fn runtime() -> Error {
    Error::new(ErrorKind::ChatClient, "primary").with_source(Marker("runtime"))
}

fn cancelled() -> Error {
    Error::new(ErrorKind::Cancelled, "cancelled").with_source(Marker("cancelled"))
}

fn close_failure() -> Error {
    Error::new(ErrorKind::ChatClient, "close failed").with_source(Marker("close"))
}

fn mark(error: &Error) -> &str {
    error.downcast_ref::<Marker>().map_or("", |marker| marker.0)
}

fn noop() -> Tool {
    tool("lifecycle_noop", &[], |_| "done".to_owned())
}

fn text(text: &str) -> ChatResponseUpdate {
    update(vec![Content::text(text)])
}

fn two_updates() -> Client {
    Client::new([vec![text("first"), text("second")]])
}

/// Reads to the end and gives the error.
async fn fail(mut stream: LoopStream) -> Error {
    in_time(async {
        loop {
            if let Err(error) = stream.next().await.unwrap() {
                return error;
            }
        }
    })
    .await
}

#[tokio::test]
async fn test_close_releases_active_provider_turn_and_is_idempotent() {
    let client = two_updates();
    let mut stream = client.open(&[noop()], 2);
    assert_eq!(stream.next().await.unwrap().unwrap().text(), "first");
    assert_eq!(client.choices(), [ToolMode::Auto]);
    assert_eq!(client.fake.open_requests(), 1);
    for _ in 0..2 {
        in_time(stream.close()).await.unwrap();
        assert_eq!(client.fake.open_requests(), 0);
        assert_eq!(client.cleaned(), [0]);
    }
}

#[tokio::test]
async fn test_async_context_closes_stream_after_break() {
    let client = two_updates();
    {
        let mut stream = client.open(&[noop()], 2);
        assert_eq!(stream.next().await.unwrap().unwrap().text(), "first");
        assert_eq!(client.fake.open_requests(), 1);
    }
    assert_eq!(client.choices(), [ToolMode::Auto]);
    assert_eq!(client.fake.open_requests(), 0, "a drop ends the request");
}

#[tokio::test]
async fn test_close_before_start_does_not_call_provider() {
    let client = two_updates();
    let mut stream = client.open(&[noop()], 2);
    assert_eq!(client.fake.calls(), 0);
    in_time(stream.close()).await.unwrap();
    assert_eq!(client.fake.calls(), 0);
    assert_eq!(client.cleaned().len(), 0);
}

#[tokio::test]
async fn test_zero_iteration_final_no_tools_stream_closes_on_early_stop() {
    let mut client = Client::new::<Reply>([]);
    client.fake = client.fake.with_final(vec![text("final")]);
    let mut stream = client.open(&[noop()], 0);
    assert_eq!(stream.next().await.unwrap().unwrap().text(), "final");
    assert_eq!(client.choices(), [ToolMode::None]);
    in_time(stream.close()).await.unwrap();
    assert_eq!(client.fake.open_requests(), 0);
    assert_eq!(client.cleaned(), [0]);
}

#[tokio::test]
async fn test_normal_local_tool_roundtrip_cleans_each_turn_and_keeps_final_response() {
    for stops_in_second_turn in [false, true] {
        let increment = tool("lifecycle_increment", &["value"], |arguments| {
            assert_eq!(arguments["value"], json!("1"));
            "2".to_owned()
        });
        let call = Content::function_call("call-1", "lifecycle_increment", r#"{"value": "1"}"#);
        let client = Client::new([vec![update(vec![call])], vec![text("completed"), text("!")]]);
        let mut stream = client.open(std::slice::from_ref(&increment), 2);
        let mut updates = Vec::new();
        while let Some(update) = in_time(stream.next()).await {
            updates.push(update.unwrap());
            if stops_in_second_turn && updates.last().unwrap().text() == "completed" {
                in_time(stream.close()).await.unwrap();
                break;
            }
        }
        assert_eq!(client.choices(), [ToolMode::Auto, ToolMode::Auto]);
        assert_eq!(client.fake.open_requests(), 0);
        assert_eq!(client.cleaned(), [0, 1]);
        assert_eq!(increment.call_count(), 1);
        let shown = updates.iter().flat_map(|update| &update.contents);
        let shown: Vec<&str> = shown.map(Content::type_name).collect();
        assert_eq!(shown[..3], ["function_call", "function_result", "text"]);
        if stops_in_second_turn {
            assert_eq!(updates.len(), 3);
            continue;
        }
        assert_eq!(updates.len(), 4);
        let response = stream.finish().await.unwrap().response;
        assert_eq!(response.text(), "completed!");
        assert_eq!(kinds(&response.messages)[0], "function_call");
        assert_eq!(results(&response.messages), [("call-1", "2")]);
    }
}

#[tokio::test]
async fn test_outer_update_transform_error_closes_inner_provider_stream() {
    for (fault, name) in [(runtime as Fault, "runtime"), (cancelled, "cancelled")] {
        let client = two_updates();
        let stream = client.open(&[noop()], 2).watch(FailingWatch(fault));
        assert_eq!(mark(&fail(stream).await), name);
        assert_eq!(client.choices(), [ToolMode::Auto]);
        assert_eq!(client.fake.open_requests(), 0);
    }
}

#[tokio::test]
async fn test_provider_error_identity_survives_successful_inner_cleanup() {
    for (fault, name) in [(runtime as Fault, "runtime"), (cancelled, "cancelled")] {
        let client = Client::new([Reply::Broken(vec![text("first")], fault())]);
        let mut stream = client.open(&[noop()], 2);
        assert_eq!(stream.next().await.unwrap().unwrap().text(), "first");
        assert_eq!(mark(&fail(stream).await), name);
        assert_eq!(client.fake.open_requests(), 0);
        assert_eq!(client.cleaned(), [0]);
    }
}

/// Reads in a task until the model is silent, and ends the task then.
async fn cancel_reader(client: &Client, model_calls: u32) {
    let mut stream = client.open(&[noop()], model_calls);
    let waits = Arc::new(Notify::new());
    let signal = Arc::clone(&waits);
    let reader = tokio::spawn(async move {
        while let Some(update) = stream.next().await {
            update.unwrap();
            signal.notify_one();
        }
    });
    in_time(waits.notified()).await;
    assert_eq!(client.fake.open_requests(), 1);
    reader.abort();
    assert!(in_time(reader).await.unwrap_err().is_cancelled());
    assert_eq!(client.fake.open_requests(), 0);
}

#[tokio::test]
async fn test_cancelling_consumer_task_closes_suspended_provider_stream() {
    let client = Client::new([Reply::Silent(vec![text("first")])]);
    cancel_reader(&client, 2).await;
    assert_eq!(client.choices(), [ToolMode::Auto]);
}

#[tokio::test]
async fn test_public_function_loop_preserves_primary_failure_when_provider_close_fails() {
    for model_calls in [2, 0] {
        for failure in ["iteration", "finalizer", "transform", "cancel"] {
            let updates = vec![text("first")];
            let reply = match failure {
                "iteration" => Reply::Broken(updates, runtime()),
                "cancel" => Reply::Silent(updates),
                _ => Reply::Updates(updates),
            };
            let mut client = Client::new([reply.clone()]);
            client.fake = client.fake.with_final(reply);
            client.close_error = Some(close_failure);
            client.final_error = (failure == "finalizer").then_some(runtime);
            if failure == "cancel" {
                cancel_reader(&client, model_calls).await;
            } else {
                let mut stream = client.open(&[noop()], model_calls);
                if failure == "transform" {
                    stream = stream.watch(FailingWatch(runtime));
                }
                assert_eq!(mark(&fail(stream).await), "runtime", "{failure}");
            }
            let mode = if model_calls == 0 {
                ToolMode::None
            } else {
                ToolMode::Auto
            };
            assert_eq!(client.choices(), [mode], "{failure}");
            assert_eq!(client.fake.open_requests(), 0, "{failure}");
        }
    }
}

#[tokio::test]
async fn test_public_function_loop_propagates_provider_close_error_without_primary_failure() {
    for model_calls in [2, 0] {
        for closes in [true, false] {
            let mut client = Client::new([vec![text("first")]]);
            client.fake = client.fake.with_final(vec![text("first")]);
            client.close_error = Some(close_failure);
            let mut stream = client.open(&[noop()], model_calls);
            let error = if closes {
                assert_eq!(stream.next().await.unwrap().unwrap().text(), "first");
                in_time(stream.close()).await.unwrap_err()
            } else {
                fail(stream).await
            };
            assert_eq!(mark(&error), "close");
            let mode = if model_calls == 0 {
                ToolMode::None
            } else {
                ToolMode::Auto
            };
            assert_eq!(client.choices(), [mode]);
            assert_eq!(client.fake.open_requests(), 0);
            assert_eq!(client.cleaned(), [0]);
        }
    }
}
