//! An agent as a tool, when a tool of the inner or of the outer agent needs an approval.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_agent::{ChatAgent, OwnKeys};
use agent_framework_core::types::{
    AgentResponse, ConsentRequest, Content, FunctionCall, Message, Result, Role,
};
use agent_framework_core::{
    AgentExt, IntoMessages, MiddlewareSet, Session, Tool, ToolContext, ToolError, Values,
};
use agent_framework_engine::pending_approvals;
use agent_framework_testkit::{FakeClient, Reply, answer, in_time, results, say, tool};
use serde_json::{Value, json};

use crate::policy::Policy;
use crate::support::{Seen, map, only_text};

pub(super) type Count = Arc<AtomicUsize>;

/// A tool without arguments that counts how often it runs.
pub(super) fn counting(name: &str) -> (Tool, Count) {
    let count = Count::default();
    let runs = Arc::clone(&count);
    let tool = tool(name, &[], move |_| {
        runs.fetch_add(1, Ordering::SeqCst);
        "done".to_owned()
    });
    (tool, count)
}

pub(super) fn runs(count: &Count) -> usize {
    count.load(Ordering::SeqCst)
}

pub(super) fn call(name: &str, arguments: &Value) -> Reply {
    let call = FunctionCall::new(format!("{name}-call"), name, arguments.to_string());
    answer(vec![call.into()]).into()
}

pub(super) fn delegate_call() -> Reply {
    call("delegate", &json!({"task": "work"}))
}

/// Runs one turn. Both ways to read it must give the same.
pub(super) async fn run(
    agent: &ChatAgent,
    input: impl IntoMessages,
    session: &Session,
    middleware: Option<Policy>,
    is_streamed: bool,
) -> Result<AgentResponse> {
    let middleware = middleware.map_or_else(MiddlewareSet::new, Policy::set);
    let run = agent.run(input).session(session).middleware(middleware);
    if is_streamed {
        in_time(run.stream().finish()).await
    } else {
        in_time(run).await
    }
}

fn text_of(error: ToolError) -> String {
    match error {
        ToolError::Failed(error) => error.message().to_owned(),
        other => panic!("another kind of error: {other:?}"),
    }
}

pub(super) fn from_person(content: Content) -> Message {
    Message::new(Role::USER, vec![content])
}

pub(super) fn delegated(answer: &AgentResponse) -> &str {
    let results = results(&answer.messages);
    let (_, text) = results
        .iter()
        .find(|(id, _)| *id == "delegate-call")
        .unwrap();
    text
}

#[tokio::test]
async fn test_chat_agent_as_tool_auto_approves_child_tool_with_middleware() {
    let places = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&places);
    let weather = tool("read_weather", &["location"], move |values| {
        seen.lock().unwrap().push(values["location"].clone());
        format!("Weather for {}", values["location"])
    });
    let observed: Arc<Mutex<Vec<Content>>> = Arc::default();
    let calls = Arc::clone(&observed);
    let policy = Policy::with_rule("tool_approval", move |call| {
        calls.lock().unwrap().push(call.clone());
        call.as_function_call().unwrap().name == "read_weather"
    });
    let place = json!({"location": "Amsterdam"});
    let client = FakeClient::new([
        call("read_weather", &place),
        say("The weather is cloudy.").into(),
    ]);
    let agent = ChatAgent::builder(client).name("WeatherAgent");
    let agent = agent
        .tools(weather.needs_approval())
        .middleware(policy.set());
    let tool = agent.build().unwrap().as_tool().build().unwrap();
    let task = map(json!({"task": "Check Amsterdam weather"}));
    let result = in_time(tool.invoke(task, ToolContext::default()))
        .await
        .unwrap();
    assert_eq!(*places.lock().unwrap(), ["Amsterdam"]);
    let observed = observed.lock().unwrap();
    assert_eq!(observed.len(), 1);
    assert_eq!(observed[0].to_json()["arguments"], place.to_string());
    assert_eq!(only_text(&result), "The weather is cloudy.");
}

#[tokio::test]
async fn test_chat_agent_as_tool_fails_closed_for_unresolved_child_approval() {
    let (delete, count) = counting("delete_weather_data");
    let client = FakeClient::new([call("delete_weather_data", &json!({}))]);
    let agent = ChatAgent::builder(client).name("WeatherAgent");
    let agent = agent
        .tools(delete.needs_approval())
        .middleware(Policy::new("tool_approval").set());
    let tool = agent.build().unwrap().as_tool().build().unwrap();
    let task = map(json!({"task": "Delete weather data"}));
    let error = in_time(tool.invoke(task, ToolContext::default())).await;
    let error = text_of(error.unwrap_err());
    for part in [
        "sub-agent requested approval for delete_weather_data",
        "approval middleware",
        "Use a workflow for interactive, delayed, or durable approval",
    ] {
        assert!(error.contains(part), "{error}");
    }
    assert_eq!(runs(&count), 0);
}

#[tokio::test]
async fn test_chat_agent_as_tool_child_approval_does_not_dispatch_same_named_parent_tool() {
    for (is_streamed, shares) in [(false, false), (false, true), (true, false), (true, true)] {
        let (of_child, child_runs) = counting("guarded_write");
        let (of_parent, parent_runs) = counting("guarded_write");
        let child = FakeClient::new([call("guarded_write", &json!({}))]);
        let child = ChatAgent::builder(child).name("ChildAgent");
        let child = child.tools(of_child.needs_approval()).build().unwrap();
        let requests: Arc<Mutex<Vec<Content>>> = Arc::default();
        let seen = Arc::clone(&requests);
        let mut delegate = child
            .as_tool()
            .name("delegate")
            .on_update(move |update, _| {
                let asked = update.contents.into_iter();
                seen.lock()
                    .unwrap()
                    .extend(asked.filter(|one| one.user_input_request));
                std::future::ready(())
            });
        if shares {
            delegate = delegate.shares_session();
        }
        let client = FakeClient::new([
            delegate_call(),
            say("The delegated write was blocked.").into(),
            say("The stale approval was ignored.").into(),
        ]);
        let parent = ChatAgent::builder(client).tools([delegate.build().unwrap(), of_parent]);
        let parent = parent.build().unwrap();
        let session = Session::new();
        let first = run(&parent, "Delegate the write.", &session, None, is_streamed).await;
        let first = first.unwrap();
        assert_eq!(first.user_input_requests().count(), 0);
        assert_eq!(first.text(), "The delegated write was blocked.");
        assert!(pending_approvals(&session).unwrap().is_empty());

        let request = requests.lock().unwrap().remove(0);
        let stale = request.to_approval_response(true).unwrap();
        let input = from_person(stale);
        let second = run(&parent, input, &session, None, is_streamed)
            .await
            .unwrap();
        // The model hears nothing of an answer to a request that this agent never made.
        assert_eq!(second.user_input_requests().count(), 0);
        assert_eq!((runs(&child_runs), runs(&parent_runs)), (0, 0));
    }
}

#[tokio::test]
async fn test_chat_agent_as_tool_preserves_non_approval_requests_from_mixed_child_batch() {
    for is_streamed in [false, true] {
        let (write, count) = counting("guarded_write");
        let link = "https://example.com/consent";
        let consent = ConsentRequest {
            id: None,
            consent_link: link.to_owned(),
        };
        let child = FakeClient::new([answer(vec![
            FunctionCall::new("child-write", "guarded_write", "{}").into(),
            consent.into(),
        ])]);
        let child = ChatAgent::builder(child).name("ChildAgent");
        let child = child.tools(write.needs_approval()).build().unwrap();
        let delegate = child.as_tool().name("delegate").shares_session();
        let parent = ChatAgent::builder(FakeClient::new([delegate_call()]));
        let parent = parent.tools(delegate.build().unwrap()).build().unwrap();
        let session = Session::new();
        let result = run(&parent, "Delegate the write.", &session, None, is_streamed).await;
        let result = result.unwrap();
        let asked: Vec<_> = result.user_input_requests().map(Content::to_json).collect();
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0]["type"], "oauth_consent_request");
        assert_eq!(asked[0]["consent_link"], link);
        assert!(pending_approvals(&session).unwrap().is_empty());
        assert_eq!(runs(&count), 0);
    }
}

#[tokio::test]
async fn test_chat_agent_as_tool_shared_session_requires_distinct_tool_approval_source_ids() {
    for (key, can_run) in [("tool_approval", false), ("child_tool_approval", true)] {
        for of_run in [false, true] {
            let child = ChatAgent::builder(FakeClient::default()).name("ChildAgent");
            let child = child.middleware(Policy::new(key).set()).build().unwrap();
            let has_run = Count::default();
            let seen = Arc::clone(&has_run);
            let child = Seen {
                agent: child,
                look: move |_: &_| {
                    seen.fetch_add(1, Ordering::SeqCst);
                },
            };
            let delegate = agent_framework_agent::AgentTool::new(Arc::new(child));
            let delegate = delegate.name("delegate").shares_session().build().unwrap();
            let client = FakeClient::new([delegate_call(), say("Done.").into()]);
            let mut parent = ChatAgent::builder(client).tools(delegate);
            let policy = Policy::new("tool_approval");
            if !of_run {
                parent = parent.middleware(policy.clone().set());
            }
            let policy = of_run.then_some(policy);
            let parent = parent.build().unwrap();
            let result = run(&parent, "Delegate.", &Session::new(), policy, false).await;
            assert_eq!(runs(&has_run) == 1, can_run);
            assert_eq!(result.unwrap().text(), "Done.");
        }
    }
}

#[tokio::test]
async fn test_chat_agent_as_tool_approved_delegation_does_not_confuse_framework_approval_state() {
    for is_streamed in [false, true] {
        let child_client = FakeClient::new([say("Child completed.")]);
        let child = ChatAgent::builder(child_client.clone()).name("ChildAgent");
        let child = child.middleware(Policy::new("tool_approval").set());
        let delegate = child.build().unwrap().as_tool().name("delegate");
        let delegate = delegate.needs_approval().shares_session().build().unwrap();
        let client = FakeClient::new([delegate_call(), say("Parent completed.").into()]);
        let parent = ChatAgent::builder(client).tools(delegate).build().unwrap();
        let session = Session::new();
        let first = run(&parent, "Delegate the task.", &session, None, is_streamed).await;
        let first = first.unwrap();
        let request = first.user_input_requests().next().unwrap();
        let yes = request.to_approval_response(true).unwrap();
        let input = from_person(yes);
        let result = run(&parent, input, &session, None, is_streamed)
            .await
            .unwrap();
        assert_eq!(delegated(&result), "Child completed.");
        assert_eq!(child_client.calls(), 1);
        assert_eq!(result.text(), "Parent completed.");
    }
}

#[tokio::test]
async fn test_chat_agent_as_tool_does_not_restore_custom_approval_queue_on_fresh_delegation() {
    let (first, first_runs) = counting("first_write");
    let (second, second_runs) = counting("second_write");
    let client = FakeClient::new([
        answer(vec![
            FunctionCall::new("first-write", "first_write", "{}").into(),
            FunctionCall::new("second-write", "second_write", "{}").into(),
        ]),
        say("Fresh delegation completed."),
    ]);
    let child = ChatAgent::builder(client.clone()).name("ChildAgent");
    let child = child
        .tools([first.needs_approval(), second.needs_approval()])
        .middleware(Policy::new("child_approval").set());
    let tool = child
        .build()
        .unwrap()
        .as_tool()
        .shares_session()
        .build()
        .unwrap();
    let session = Session::new();
    let invoke = async |task: &str| {
        let context = ToolContext {
            session: Some(session.clone()),
            values: Values::new().with(OwnKeys::default()),
            ..ToolContext::default()
        };
        in_time(tool.invoke(map(json!({"task": task})), context)).await
    };
    let error = invoke("First delegation").await.unwrap_err();
    assert!(text_of(error).contains("sub-agent requested approval"));
    assert!(!session.state().unwrap().contains_key("child_approval"));
    let result = invoke("Fresh delegation").await.unwrap();
    assert_eq!(only_text(&result), "Fresh delegation completed.");
    assert_eq!(
        (client.calls(), runs(&first_runs), runs(&second_runs)),
        (2, 0, 0)
    );
}
