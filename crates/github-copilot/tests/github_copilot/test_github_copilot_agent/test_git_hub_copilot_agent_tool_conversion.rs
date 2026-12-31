use std::sync::{Arc, Mutex};

use agent_framework_agent::AgentTool;
use agent_framework_core::types::{AgentResponse, Content, JsonMap, Message, Result};
use agent_framework_core::{
    Agent, AgentContext, AgentExt, AgentInfo, AgentStream, BoxFuture, ContextProvider, Middleware,
    MiddlewareFuture, MiddlewareSet, Next, RunRequest, Session, Tool, ToolContext, Turn,
};
use agent_framework_github_copilot::CopilotOptions;
use agent_framework_github_copilot::copilot_sdk::tool::ToolHandler;
use agent_framework_github_copilot::copilot_sdk::{
    Error as SdkError, Tool as SdkTool, ToolInvocation, ToolResult,
};
use agent_framework_testkit::{failing_tool, in_time, tool};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Notify;

use super::existing;
use crate::common::{FakeCopilot, Step, calls, idle, message, run, stream, tool_names};

fn my_tool() -> Tool {
    let answer = |arguments: &JsonMap| format!("Result: {}", arguments["arg"].as_str().unwrap());
    tool("my_tool", &["arg"], answer)
}

/// Copilot calls the tool one time, and the test gets what it hears.
async fn result_of(tool: Tool, arguments: Value) -> Value {
    let name = tool.name().to_owned();
    let fake = FakeCopilot::saying([calls("1", &name, &arguments), idle()]);
    let agent = fake.builder().tools(tool).build().unwrap();
    in_time(agent.run("Hi")).await.unwrap();
    fake.answer("1")
}

#[tokio::test]
async fn test_function_tool_conversion() {
    let fake = FakeCopilot::usual();
    let schema = json!({ "type": "object", "properties": { "arg": { "type": "string" } } });
    let answer = |_: JsonMap, _| async { "done" };
    let tool = Tool::with_schema("my_tool", "A test tool.", schema.clone(), answer);
    let agent = fake.builder().tools(tool).build().unwrap();
    in_time(agent.run("Hi")).await.unwrap();
    let sent = fake.created();
    assert_eq!(tool_names(&sent), ["my_tool"]);
    let sent = &sent["tools"]["definitions"][0];
    assert_eq!(sent["description"], "A test tool.");
    assert_eq!(sent["parameters"], schema);
}

#[tokio::test]
async fn test_tool_handler_returns_success_result() {
    let result = result_of(my_tool(), json!({ "arg": "test" })).await;
    assert_eq!(result["resultType"], "success");
    assert_eq!(result["textResultForLlm"], "Result: test");
}

#[tokio::test]
async fn test_tool_handler_returns_failure_result_on_error() {
    let tool = failing_tool("failing_tool", "Something went wrong");
    let result = result_of(tool, json!({})).await;
    assert_eq!(result["resultType"], "failure");
    assert_eq!(result["textResultForLlm"], "Error: Something went wrong");
    assert_eq!(result["error"], "Something went wrong");
}

#[tokio::test]
async fn test_tool_handler_with_empty_arguments() {
    for arguments in [json!({}), Value::Null] {
        let tool = tool("no_args_tool", &[], |_| "no args result".to_owned());
        let result = result_of(tool, arguments).await;
        assert_eq!(result["resultType"], "success");
        assert_eq!(result["textResultForLlm"], "no args result");
    }
}

#[tokio::test]
async fn test_tool_handler_returns_empty_text_when_tool_returns_no_text() {
    let schema = json!({ "type": "object", "properties": {} });
    let image = Content::data(b"\x89PNG\r\n\x1a\n", "image/png");
    let answers: [Option<Vec<Content>>; 3] =
        [None, Some(vec![Content::text("")]), Some(vec![image])];
    for contents in answers {
        let answer = move |_: JsonMap, _| std::future::ready(contents.clone());
        let tool = Tool::with_schema("no_text_tool", "", schema.clone(), answer);
        let result = result_of(tool, json!({})).await;
        assert_eq!(result["resultType"], "success");
        assert_eq!(result["textResultForLlm"], "");
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
struct Query {
    query: String,
}

type Seen<T> = Arc<Mutex<Vec<T>>>;

/// A value of the program for its tools.
#[derive(Debug, Clone, PartialEq)]
struct User(&'static str);

/// A tool that remembers the user and the session of each call.
fn lookup() -> (Tool, Seen<(User, Session)>) {
    let seen = Seen::default();
    let list = Arc::clone(&seen);
    let look = move |arguments: Query, context: ToolContext| {
        let user = context.values.get::<User>().unwrap().clone();
        let answer = format!("{}:{}", user.0, arguments.query);
        let mut list = list.lock().unwrap();
        list.push((user, context.session.unwrap()));
        async move { answer }
    };
    let tool = Tool::with_context("lookup", "Look something up for the current user.", look);
    (tool, seen)
}

#[tokio::test]
async fn test_run_forwards_function_invocation_kwargs_to_tools() {
    let (tool, seen) = lookup();
    let call = calls("1", "lookup", &json!({ "query": "orders" }));
    let fake = FakeCopilot::saying([call, idle()]);
    let agent = fake.builder().tools(tool).build().unwrap();
    let session = Session::new();
    let run = agent.run("Hello").session(&session);
    in_time(run.value(User("u-1"))).await.unwrap();
    assert_eq!(fake.answer("1")["resultType"], "success");
    assert_eq!(fake.answer("1")["textResultForLlm"], "u-1:orders");
    let seen = seen.lock().unwrap();
    assert_eq!(*seen, [(User("u-1"), session)]);
    let sent = &fake.created()["tools"]["definitions"][0]["parameters"]["properties"];
    assert_eq!(sent.as_object().unwrap().len(), 1);
}

/// An inner agent that changes the session of the outer one.
struct Child<F> {
    info: AgentInfo,
    middleware: Vec<String>,
    states: Seen<JsonMap>,
    change: F,
}

impl<F: Fn(&Session)> Child<F> {
    fn new(change: F) -> (Self, Seen<JsonMap>) {
        let states = Seen::default();
        let child = Self {
            info: AgentInfo {
                id: "child".into(),
                name: Some("ChildAgent".into()),
                description: None,
            },
            middleware: Vec::new(),
            states: Arc::clone(&states),
            change,
        };
        (child, states)
    }
}

impl<F: Fn(&Session) + Send + Sync> Agent for Child<F> {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        let session = request.session.unwrap();
        self.states.lock().unwrap().push(session.state().unwrap());
        (self.change)(&session);
        let answer = Message::assistant("Child completed.");
        AgentStream::from_response(AgentResponse::new(vec![answer]))
    }

    fn approval_keys(&self) -> Vec<String> {
        self.middleware.clone()
    }
}

fn delegate(child: impl Agent + 'static) -> Tool {
    let tool = AgentTool::new(child).name("delegate");
    tool.shares_session().build().unwrap()
}

fn delegates() -> FakeCopilot {
    let call = calls("1", "delegate", &json!({ "task": "Run child" }));
    FakeCopilot::saying([call, message("Done"), idle()])
}

struct StateProvider {
    declares_key: bool,
}

impl ContextProvider for StateProvider {
    fn id(&self) -> &'static str {
        "provider-state"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        let state = json!({ "ordinary": "parent-value" });
        turn.session.set("provider-state", state);
        turn.session.set("counter", 0);
        if self.declares_key {
            let handle = "parent-handle".to_owned();
            turn.session.set("parent_provider_session", handle);
        }
        Box::pin(std::future::ready(Ok(())))
    }
}

#[tokio::test]
async fn test_nested_agent_tool_receives_parent_service_state_ownership() {
    for declares_key in [false, true] {
        let (child, states) = Child::new(move |session: &Session| {
            let counter: i64 = session.get("counter").unwrap().unwrap();
            session.set("counter", counter + 1);
            if declares_key {
                session.set("parent_provider_session", "child-handle".to_owned());
            }
        });
        let fake = delegates();
        let mut parent = fake.builder().tools(delegate(child));
        if declares_key {
            parent = parent.session_key("parent_provider_session");
        }
        let parent = parent.context_provider(StateProvider { declares_key });
        let session = Session::new();
        in_time(parent.build().unwrap().run("Hello").session(&session))
            .await
            .unwrap();

        assert_eq!(fake.answer("1")["resultType"], "success");
        let states = states.lock().unwrap();
        assert_eq!(states.len(), 1);
        assert_eq!(states[0]["provider-state"]["ordinary"], "parent-value");
        assert!(!states[0].contains_key("parent_provider_session"));
        assert_eq!(session.get("counter").unwrap(), Some(1));
        let handle: Option<String> = session.get("parent_provider_session").unwrap();
        assert_eq!(handle.is_some(), declares_key);
        assert!(handle.is_none_or(|handle| handle == "parent-handle"));
    }
}

/// Middleware that keeps approvals under this key.
struct Approvals(&'static str);

impl Middleware<AgentContext> for Approvals {
    fn handle<'a>(
        &'a self,
        context: &'a mut AgentContext,
        next: Next<'a, AgentContext>,
    ) -> MiddlewareFuture<'a, AgentContext> {
        let session = context.request.session.as_ref().unwrap();
        session.set(self.0, json!({ "rules": [] }));
        Box::pin(async move { next.run(context).await })
    }

    fn session_keys(&self) -> Vec<String> {
        vec![self.0.to_owned()]
    }
}

#[tokio::test]
async fn test_nested_agent_tool_isolates_parent_tool_approval_state() {
    for is_of_agent in [true, false] {
        let (child, states) = Child::new(|session: &Session| {
            session.set("parent-approval", json!({ "replaced": true }));
            session.set("ordinary", "child-value".to_owned());
        });
        let (tool, seen) = lookup();
        let fake = FakeCopilot::saying([
            calls("1", "delegate", &json!({ "task": "Run child" })),
            calls("2", "lookup", &json!({ "query": "q" })),
            idle(),
        ]);
        let parent = fake.builder().tools([delegate(child), tool]);
        let mut of_run = MiddlewareSet::new();
        let parent = if is_of_agent {
            parent.middleware(Approvals("parent-approval"))
        } else {
            of_run.agent.push(Arc::new(Approvals("parent-approval")));
            parent
        };
        let session = Session::new();
        let parent = parent.build().unwrap();
        let run = parent.run("Hello").session(&session).middleware(of_run);
        in_time(run.value(User("contoso"))).await.unwrap();

        assert_eq!(fake.answer("1")["resultType"], "success");
        assert_eq!(fake.answer("2")["resultType"], "success");
        assert!(!states.lock().unwrap()[0].contains_key("parent-approval"));
        let state = session.state().unwrap();
        assert_eq!(state["parent-approval"], json!({ "rules": [] }));
        assert_eq!(state["ordinary"], "child-value");
        assert_eq!(seen.lock().unwrap()[0].0, User("contoso"));
    }
}

#[tokio::test]
async fn test_nested_agent_tool_rejects_shared_tool_approval_source_id() {
    let (mut child, states) = Child::new(|_: &Session| {});
    child.middleware.push("shared-approval".to_owned());
    let fake = delegates();
    let parent = fake.builder().tools(delegate(child));
    let parent = parent.middleware(Approvals("shared-approval"));
    let session = Session::new();
    in_time(parent.build().unwrap().run("Hello").session(&session))
        .await
        .unwrap();
    let result = fake.answer("1");
    assert_eq!(result["resultType"], "failure");
    let error = result["error"].as_str().unwrap();
    assert!(error.contains("shared-approval"), "{error}");
    assert_eq!(states.lock().unwrap().len(), 0);
}

#[tokio::test]
async fn test_run_streaming_forwards_function_invocation_kwargs_to_tools() {
    let (tool, seen) = lookup();
    let call = calls("1", "lookup", &json!({ "query": "q" }));
    let fake = FakeCopilot::saying([call, idle()]);
    let agent = fake.builder().tools(tool).build().unwrap();
    in_time(stream(agent.run("Hello").value(User("contoso"))))
        .await
        .unwrap();
    assert_eq!(fake.answer("1")["resultType"], "success");
    assert_eq!(seen.lock().unwrap()[0].0, User("contoso"));
}

#[tokio::test]
async fn test_resumed_session_forwards_function_invocation_kwargs_to_tools() {
    let (tool, seen) = lookup();
    let call = calls("1", "lookup", &json!({ "query": "q" }));
    let fake = FakeCopilot::saying([call, idle()]);
    let agent = fake.builder().tools(tool).build().unwrap();
    in_time(agent.run("Hello").session(&existing()).value(User("u-2")))
        .await
        .unwrap();
    assert_eq!(fake.sent("session.create").len(), 0);
    assert_eq!(tool_names(&fake.resumed()), ["lookup"]);
    assert_eq!(seen.lock().unwrap()[0].0, User("u-2"));
}

#[tokio::test]
async fn test_tool_without_context_parameter_ignores_function_invocation_kwargs() {
    let call = calls("1", "my_tool", &json!({ "arg": "hi" }));
    let fake = FakeCopilot::saying([call, idle()]);
    let agent = fake.builder().tools(my_tool()).build().unwrap();
    in_time(agent.run("Hello").value(User("u-3")))
        .await
        .unwrap();
    assert_eq!(fake.answer("1")["resultType"], "success");
    assert_eq!(fake.answer("1")["textResultForLlm"], "Result: hi");
}

fn whoami() -> Tool {
    let answer = |_: JsonMap, context: ToolContext| {
        std::future::ready(context.values.get::<User>().unwrap().0)
    };
    let schema = json!({ "type": "object", "properties": {} });
    Tool::with_schema("whoami", "Return the calling tenant.", schema, answer)
}

/// Two runs in one conversation. The first one waits in the middle, and the second one must not start before its end.
async fn two_runs(is_streamed: bool) {
    let go = Arc::new(Notify::new());
    let ask = |id: &str| Step::from(calls(id, "whoami", &json!({})));
    let fake = FakeCopilot::new([
        vec![Step::Wait(Arc::clone(&go)), ask("a"), idle().into()],
        vec![ask("b"), idle().into()],
    ]);
    let agent = fake.builder().tools(whoami()).build().unwrap();
    let tenant = |name| {
        let agent = agent.clone();
        async move {
            let session = existing();
            let one = agent.run("Hi").session(&session).value(User(name));
            run(one, is_streamed).await.unwrap()
        }
    };
    let first = tokio::spawn(tenant("a"));
    fake.until(|fake| fake.prompts().len() == 1).await;
    let second = tokio::spawn(tenant("b"));
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    assert_eq!(fake.sent("session.resume").len(), 1);
    go.notify_one();
    in_time(async {
        first.await.unwrap();
        second.await.unwrap();
    })
    .await;
    assert_eq!(fake.sent("session.resume").len(), 2);
    assert_eq!(fake.answer("a")["textResultForLlm"], "a");
    assert_eq!(fake.answer("b")["textResultForLlm"], "b");
}

#[tokio::test]
async fn test_overlapping_runs_on_same_session_keep_their_own_tool_context() {
    two_runs(false).await;
}

#[tokio::test]
async fn test_overlapping_streaming_runs_on_same_session_are_serialized() {
    two_runs(true).await;
}

#[tokio::test]
async fn test_session_run_lock_released_after_failed_run() {
    let fake = FakeCopilot::usual().failing("session.send", "boom");
    let (agent, session) = (fake.agent(), Session::new());
    let failed = in_time(agent.run("Hi").session(&session)).await;
    assert!(failed.unwrap_err().to_string().contains("boom"));
    fake.repair("session.send");
    let answer = in_time(agent.run("Hi").session(&session)).await.unwrap();
    assert_eq!(answer.text(), "Test response");
}

#[tokio::test]
async fn test_runs_on_different_sessions_are_not_serialized() {
    let gates = [(); 2].map(|()| Arc::new(Notify::new()));
    let turns = gates
        .each_ref()
        .map(|gate| vec![Step::Wait(Arc::clone(gate)), idle().into()]);
    let fake = FakeCopilot::new(turns);
    let agent = fake.agent();
    let one = |id: &str| {
        let (agent, session) = (agent.clone(), Session::new());
        session.set_service_id(Some(id.into()));
        tokio::spawn(async move { agent.run("Hi").session(&session).await.unwrap() })
    };
    let runs = [one("session-1"), one("session-2")];
    // Both are in the middle at the same time.
    fake.until(|fake| fake.prompts().len() == 2).await;
    for gate in gates {
        gate.notify_one();
    }
    for run in runs {
        in_time(run).await.unwrap();
    }
}

struct Direct;

#[async_trait]
impl ToolHandler for Direct {
    async fn call(&self, _call: ToolInvocation) -> std::result::Result<ToolResult, SdkError> {
        Ok(ToolResult::Text("direct result".to_owned()))
    }
}

/// A tool that the caller made for the SDK.
fn direct() -> CopilotOptions {
    CopilotOptions::default().with_session(|session| {
        let tool = SdkTool::new("direct_tool").with_description("A tool of the SDK");
        session.tools.definitions = Some(vec![tool.with_handler(Arc::new(Direct))]);
    })
}

#[tokio::test]
async fn test_copilot_tool_passthrough() {
    let fake = FakeCopilot::saying([calls("1", "direct_tool", &json!({})), idle()]);
    let agent = fake.builder().options(direct()).build().unwrap();
    in_time(agent.run("Hi")).await.unwrap();
    let sent = fake.created();
    assert_eq!(tool_names(&sent), ["direct_tool"]);
    let sent = &sent["tools"]["definitions"][0];
    assert_eq!(sent["description"], "A tool of the SDK");
    assert_eq!(fake.answer("1"), "direct result");
}

#[tokio::test]
async fn test_mixed_tools_conversion() {
    let arguments = json!({ "arg": "test" });
    let fake = FakeCopilot::saying([
        calls("1", "direct_tool", &json!({})),
        calls("2", "my_tool", &arguments),
        idle(),
    ]);
    let agent = fake.builder().options(direct()).tools(my_tool()).build();
    in_time(agent.unwrap().run("Hi")).await.unwrap();
    assert_eq!(tool_names(&fake.created()), ["direct_tool", "my_tool"]);
    assert_eq!(fake.answer("1"), "direct result");
    assert_eq!(fake.answer("2")["textResultForLlm"], "Result: test");
}
