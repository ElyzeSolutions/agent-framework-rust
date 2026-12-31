//! A middleware or a tool that ends the whole run with an error.

use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use agent_framework_agent::{ChatAgent, SessionHistory};
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Role};
use agent_framework_core::{
    AgentContext, AgentExt, History, Middleware, MiddlewareSet, Session, Tool, ToolCall,
    ToolContext, ToolError, from_fn,
};
use agent_framework_testkit::{
    FakeClient, Fault, answer, contents, in_time, recorded_results, results, saved_history, say,
    tool,
};
use serde_json::json;

use super::{call, weather, weather_call};

pub(super) fn failure(text: &str) -> Error {
    Error::new(ErrorKind::MiddlewareFailure, text)
}

/// Ends the run in the place of the tool.
pub(super) fn denies(text: &'static str) -> MiddlewareSet {
    MiddlewareSet::new().with_tool(from_fn(move |_: &mut ToolCall, _| {
        Box::pin(std::future::ready(Err(failure(text).into())))
    }))
}

/// Ends the run after the tool.
pub(super) fn rejects_result() -> impl Middleware<ToolCall> {
    from_fn(|call: &mut ToolCall, next| {
        Box::pin(async move {
            next.run(call).await?;
            Err(failure("result rejected").into())
        })
    })
}

/// A tool that ends the run.
fn aborts(name: &str, text: &'static str) -> Tool {
    let schema = json!({"type": "object", "properties": {}});
    let run = move |_: JsonMap, _: ToolContext| {
        std::future::ready(Err::<String, _>(ToolError::from(failure(text))))
    };
    Tool::with_schema(name, "", schema, run)
}

mod test_middleware_failure {
    use super::*;

    /// The run fails with this text after one call of the model. It gives how often the tool worked.
    async fn fails(tool: &Tool, middleware: MiddlewareSet, text: &str, is_streamed: bool) -> u32 {
        let client = FakeClient::new([call(), say("Final")]);
        let agent = ChatAgent::builder(client.clone()).tools(tool.clone());
        let agent = agent.middleware(middleware).build().unwrap();
        let run = agent.run("get the weather");
        let end = if is_streamed {
            in_time(run.stream().finish()).await
        } else {
            in_time(run).await
        };
        let error = end.unwrap_err();
        assert_eq!(
            (error.kind(), error.message()),
            (ErrorKind::MiddlewareFailure, text)
        );
        assert_eq!(client.calls(), 1);
        tool.call_count()
    }

    #[tokio::test]
    async fn test_failure_before_tool_aborts_run() {
        let count = fails(&weather(), denies("policy denied"), "policy denied", false).await;
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn test_failure_after_tool_aborts_run_before_next_model_turn() {
        let set = MiddlewareSet::new().with_tool(rejects_result());
        assert_eq!(fails(&weather(), set, "result rejected", false).await, 1);
    }

    #[tokio::test]
    async fn test_failure_streaming_reaches_stream_consumer() {
        let count = fails(&weather(), denies("policy denied"), "policy denied", true).await;
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn test_failure_from_tool_escapes_without_middleware() {
        let tool = aborts("sample_tool_function", "tool aborted the run");
        fails(&tool, MiddlewareSet::new(), "tool aborted the run", false).await;
    }

    #[tokio::test]
    async fn test_retry_uses_recorded_result_without_reexecuting_tool() {
        let work = tool("sample_tool_function", &["location"], |_| "ran".to_owned());
        let client = FakeClient::new([call(), say("Recovered")]);
        let fault = Fault::at([2]).with(failure("model failed after tool execution"));
        let agent = ChatAgent::builder(client)
            .tools(work.clone())
            .provider(History::new(SessionHistory::new()))
            .middleware(MiddlewareSet::new().with_chat(fault));
        let agent = agent.build().unwrap();
        let session = Session::new();
        let failed = in_time(agent.run("get the weather").session(&session)).await;
        let error = failed.unwrap_err();
        assert_eq!(error.message(), "model failed after tool execution");
        assert_eq!(work.call_count(), 1);
        assert_eq!(saved_history(&session), []);
        let expected = [("call_1".to_owned(), "ran".to_owned(), None)];
        assert_eq!(recorded_results(&session), expected);

        let nothing: [agent_framework_core::types::Message; 0] = [];
        let answer = in_time(agent.run(nothing).session(&session)).await.unwrap();
        assert_eq!(answer.text(), "Recovered");
        assert_eq!(work.call_count(), 1);
        assert_eq!(recorded_results(&session), []);
        let history = saved_history(&session);
        let roles: Vec<_> = history.iter().map(|one| one.role.clone()).collect();
        let expected = [Role::USER, Role::ASSISTANT, Role::TOOL, Role::ASSISTANT];
        assert_eq!(roles, expected);
        assert_eq!(results(&history), [("call_1", "ran")]);
    }

    #[tokio::test]
    async fn test_sequential_failure_keeps_prior_tool_result() {
        use agent_framework_core::types::Content;
        let done = tool("completed_tool", &[], |_| "real result".to_owned());
        let failing = aborts("failing_tool", "stop after first tool");
        let client = FakeClient::new([answer(vec![
            Content::function_call("call_completed", "completed_tool", "{}"),
            Content::function_call("call_failed", "failing_tool", "{}"),
        ])]);
        let agent = ChatAgent::builder(client)
            .tools([done.clone(), failing.clone()])
            .provider(History::new(SessionHistory::new()))
            .tool_loop(|config| config.is_parallel = false);
        let agent = agent.build().unwrap();
        let session = Session::new();
        let failed = in_time(agent.run("run both tools").session(&session)).await;
        assert_eq!(failed.unwrap_err().message(), "stop after first tool");
        assert_eq!((done.call_count(), failing.call_count()), (1, 1));
        let text = "Error: Tool execution was aborted by middleware before a result was produced.";
        let error = Some("FunctionInvocationError".to_owned());
        let expected = [
            ("call_completed".to_owned(), "real result".to_owned(), None),
            ("call_failed".to_owned(), text.to_owned(), error),
        ];
        assert_eq!(recorded_results(&session), expected);
    }

    #[tokio::test]
    async fn test_failure_cause_chain_reaches_caller() {
        let deny = from_fn(|_: &mut ToolCall, _| {
            let cause = std::io::Error::other("enforcement backend down");
            let error = failure("enforcement failed").with_source(cause);
            Box::pin(std::future::ready(Err(error.into())))
        });
        let agent = ChatAgent::builder(FakeClient::new([call()])).tools(weather());
        let agent = agent.middleware(MiddlewareSet::new().with_tool(deny));
        let agent = agent.build().unwrap();
        let error = in_time(agent.run("get the weather")).await.unwrap_err();
        assert_eq!(error.message(), "enforcement failed");
        let cause = error.downcast_ref::<std::io::Error>().unwrap();
        assert_eq!(cause.to_string(), "enforcement backend down");
    }

    /// Any other error is an answer for the model, and the run goes on.
    #[tokio::test]
    async fn test_ordinary_exception_still_becomes_tool_error() {
        let broken = from_fn(|_: &mut ToolCall, _| {
            Box::pin(std::future::ready(Err(
                Error::other("middleware bug").into()
            )))
        });
        let client = FakeClient::new([call(), say("Final")]);
        let agent = ChatAgent::builder(client.clone()).tools(weather());
        let agent = agent.middleware(MiddlewareSet::new().with_tool(broken));
        let agent = agent.build().unwrap();
        let answer = in_time(agent.run("get the weather")).await.unwrap();
        assert_eq!(client.calls(), 2);
        let contents = contents(&answer.messages).into_iter();
        let failed = contents.filter_map(|one| one.as_function_result()?.exception.clone());
        assert_eq!(failed.count(), 1);
    }

    /// Runs a tool next to a middleware that fails as soon as the tool works.
    async fn fails_beside(slow: Tool, is_started: Arc<tokio::sync::Notify>) -> FakeClient {
        let fail_fast = from_fn(move |call: &mut ToolCall, next| {
            let is_started = Arc::clone(&is_started);
            Box::pin(async move {
                if call.tool().name() == "sample_tool_function" {
                    is_started.notified().await;
                    return Err(failure("abort the batch").into());
                }
                next.run(call).await
            })
        });
        let slow_call = agent_framework_core::types::Content::function_call(
            "call_2",
            "slow_tool",
            r#"{"location": "x"}"#,
        );
        let calls = vec![weather_call("call_1", "Seattle"), slow_call];
        let client = FakeClient::new([answer(calls)]);
        let agent = ChatAgent::builder(client.clone()).tools([weather(), slow]);
        let agent = agent.middleware(MiddlewareSet::new().with_tool(fail_fast));
        let agent = agent.build().unwrap();
        let error = in_time(agent.run("run both tools")).await.unwrap_err();
        assert_eq!(error.message(), "abort the batch");
        client
    }

    /// Says that it is gone.
    struct OnDrop(Arc<Mutex<bool>>);

    impl Drop for OnDrop {
        fn drop(&mut self) {
            *self.0.lock().unwrap() = true;
        }
    }

    #[tokio::test]
    async fn test_failure_cancels_concurrent_sibling_tool() {
        let is_started = Arc::new(tokio::sync::Notify::new());
        let is_cancelled = Arc::new(Mutex::new(false));
        let (start, cancel) = (Arc::clone(&is_started), Arc::clone(&is_cancelled));
        let schema = json!({"type": "object", "properties": {"location": {"type": "string"}}});
        let slow = Tool::with_schema("slow_tool", "", schema, move |_: JsonMap, _| {
            let guard = OnDrop(Arc::clone(&cancel));
            let start = Arc::clone(&start);
            async move {
                let _guard = guard;
                start.notify_one();
                std::future::pending::<()>().await;
                "never"
            }
        });
        let client = fails_beside(slow, is_started).await;
        assert!(*is_cancelled.lock().unwrap());
        assert_eq!(client.calls(), 1);
    }

    /// Nothing can stop a function on its own thread. The caller does not wait for it, and its late result goes nowhere.
    #[tokio::test]
    async fn test_failure_with_sync_sibling_discards_late_result() {
        let is_started = Arc::new(tokio::sync::Notify::new());
        let start = Arc::clone(&is_started);
        let (release, wait) = mpsc::channel::<()>();
        let (finish, finished) = mpsc::channel::<&str>();
        let wait = Mutex::new(wait);
        let schema = json!({"type": "object", "properties": {"location": {"type": "string"}}});
        let slow = Tool::blocking("slow_tool", "", schema, move |_: JsonMap| {
            start.notify_one();
            let _ = wait.lock().unwrap().recv_timeout(Duration::from_secs(10));
            finish.send("side effect").unwrap();
            "late sync result"
        });
        let client = fails_beside(slow, is_started).await;
        assert!(finished.try_recv().is_err(), "the function still works");
        release.send(()).unwrap();
        let end =
            tokio::task::spawn_blocking(move || finished.recv_timeout(Duration::from_secs(5)));
        assert_eq!(end.await.unwrap(), Ok("side effect"));
        assert_eq!(client.calls(), 1);
    }

    #[tokio::test]
    async fn test_failure_from_agent_middleware_propagates() {
        let guard = from_fn(|_: &mut AgentContext, _| {
            Box::pin(std::future::ready(Err(failure("run denied").into())))
        });
        let client = FakeClient::default();
        let agent = ChatAgent::builder(client.clone());
        let agent = agent.middleware(MiddlewareSet::new().with_agent(guard));
        let agent = agent.build().unwrap();
        let error = in_time(agent.run("hello")).await.unwrap_err();
        assert_eq!(error.message(), "run denied");
        assert_eq!(client.calls(), 0);
    }
}
