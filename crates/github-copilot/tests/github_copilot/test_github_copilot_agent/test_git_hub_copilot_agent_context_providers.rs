use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{
    AgentResponse, Content, ErrorKind, FunctionCall, Message, Result,
};
use agent_framework_core::{
    AgentExt, BoxFuture, ContextProvider, FinishedTurn, History, HistoryStore, Middleware,
    MiddlewareFuture, Next, Session, Tool, ToolCall, ToolError, Turn,
};
use agent_framework_github_copilot::copilot_sdk::hooks::PreToolUseOutput;
use agent_framework_github_copilot::{CopilotOptions, GitHubCopilotAgentBuilder};
use agent_framework_testkit::{FakeClient, answer, contents, in_time, say, tool};
use serde_json::json;

use super::existing;
use crate::common::{FakeCopilot, Step, calls, delta, error, idle, run, tool_names};

/// Remembers what the agent tells it, and adds an instruction.
#[derive(Clone, Default)]
struct Spy(Arc<Mutex<Seen>>);

#[derive(Default)]
struct Seen {
    before: usize,
    answers: Vec<AgentResponse>,
    timeout: Option<Duration>,
}

impl Spy {
    fn before(&self) -> usize {
        self.0.lock().unwrap().before
    }

    fn answers(&self) -> Vec<AgentResponse> {
        self.0.lock().unwrap().answers.clone()
    }
}

impl ContextProvider for Spy {
    fn id(&self) -> &'static str {
        "spy-provider"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        turn.add_instructions("Injected by spy provider");
        let options = turn.values.get::<CopilotOptions>();
        let mut seen = self.0.lock().unwrap();
        seen.before += 1;
        seen.timeout = options.and_then(|options| options.timeout);
        Box::pin(std::future::ready(Ok(())))
    }

    fn after_run<'a>(&'a self, turn: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        self.0.lock().unwrap().answers.push(turn.answer.clone());
        Box::pin(std::future::ready(Ok(())))
    }
}

/// One run with a spy.
async fn spied(fake: &FakeCopilot, is_streamed: bool) -> (Spy, Result<AgentResponse>) {
    let spy = Spy::default();
    let agent = fake
        .builder()
        .context_provider(spy.clone())
        .build()
        .unwrap();
    let session = Session::new();
    let run = run(agent.run("Hello").session(&session), is_streamed);
    let answer = in_time(run).await;
    (spy, answer)
}

fn hello() -> FakeCopilot {
    FakeCopilot::saying([delta("Hello"), idle()])
}

#[tokio::test]
async fn test_before_run_called_on_run() {
    let (spy, _) = spied(&FakeCopilot::usual(), false).await;
    assert_eq!(spy.before(), 1);
}

#[tokio::test]
async fn test_after_run_called_on_run() {
    let (spy, _) = spied(&FakeCopilot::usual(), false).await;
    assert_eq!(spy.answers().len(), 1);
}

#[tokio::test]
async fn test_provider_instructions_included_in_prompt() {
    let fake = FakeCopilot::usual();
    spied(&fake, false).await.1.unwrap();
    assert!(fake.prompts()[0].contains("Injected by spy provider"));
}

#[tokio::test]
async fn test_after_run_receives_response() {
    let (spy, _) = spied(&FakeCopilot::usual(), false).await;
    assert_eq!(spy.answers()[0].text(), "Test response");
}

#[tokio::test]
async fn test_before_run_called_on_streaming() {
    let (spy, _) = spied(&hello(), true).await;
    assert_eq!(spy.before(), 1);
}

#[tokio::test]
async fn test_after_run_called_on_streaming() {
    let (spy, _) = spied(&hello(), true).await;
    assert_eq!(spy.answers().len(), 1);
}

#[tokio::test]
async fn test_provider_instructions_included_in_streaming_prompt() {
    let fake = hello();
    spied(&fake, true).await.1.unwrap();
    assert!(fake.prompts()[0].contains("Injected by spy provider"));
}

#[tokio::test]
async fn test_context_preserved_across_runs() {
    let spy = Spy::default();
    let agent = FakeCopilot::usual().builder();
    let agent = agent.context_provider(spy.clone()).build().unwrap();
    let session = Session::new();
    for (count, text) in [(1, "Hello"), (2, "Hello again")] {
        in_time(agent.run(text).session(&session)).await.unwrap();
        assert_eq!(spy.before(), count);
    }
}

struct Messages;

impl ContextProvider for Messages {
    fn id(&self) -> &'static str {
        "msg-injector"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        turn.add_messages(self.id(), [Message::user("History message")]);
        Box::pin(std::future::ready(Ok(())))
    }
}

async fn prompt_with_messages(is_streamed: bool) {
    let fake = hello();
    let agent = fake.builder().context_provider(Messages).build().unwrap();
    in_time(run(agent.run("Hello"), is_streamed)).await.unwrap();
    let prompt = fake.prompts().remove(0);
    let (context, input) = prompt.split_once("History message").unwrap();
    assert!(!context.contains("Hello") && input.contains("Hello"));
}

#[tokio::test]
async fn test_context_messages_included_in_prompt() {
    prompt_with_messages(false).await;
}

#[tokio::test]
async fn test_context_messages_included_in_streaming_prompt() {
    prompt_with_messages(true).await;
}

#[tokio::test]
async fn test_after_run_not_called_on_error() {
    let fake = FakeCopilot::usual().failing("session.send", "Request failed");
    let (spy, answer) = spied(&fake, false).await;
    assert!(answer.is_err());
    assert_eq!((spy.before(), spy.answers().len()), (1, 0));
}

#[tokio::test]
async fn test_after_run_not_called_on_streaming_error() {
    let fake = FakeCopilot::saying([error("Something went wrong")]);
    let (spy, answer) = spied(&fake, true).await;
    assert!(answer.is_err());
    assert_eq!((spy.before(), spy.answers().len()), (1, 0));
}

type Order = Arc<Mutex<Vec<String>>>;

struct Ordered(&'static str, Order);

impl ContextProvider for Ordered {
    fn id(&self) -> &str {
        self.0
    }

    fn before_run<'a>(&'a self, _: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        self.1.lock().unwrap().push(format!("before:{}", self.0));
        Box::pin(std::future::ready(Ok(())))
    }

    fn after_run<'a>(&'a self, _: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        self.1.lock().unwrap().push(format!("after:{}", self.0));
        Box::pin(std::future::ready(Ok(())))
    }
}

#[tokio::test]
async fn test_multiple_providers_ordering() {
    let order = Order::default();
    let mut agent = FakeCopilot::usual().builder();
    for name in ["A", "B", "C"] {
        agent = agent.context_provider(Ordered(name, Arc::clone(&order)));
    }
    in_time(agent.build().unwrap().run("Hello")).await.unwrap();
    let expected = [
        "before:A", "before:B", "before:C", "after:C", "after:B", "after:A",
    ];
    assert_eq!(*order.lock().unwrap(), expected);
}

struct Store(&'static str, Order);

impl HistoryStore for Store {
    fn id(&self) -> &str {
        self.0
    }

    fn load<'a>(&'a self, _: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>> {
        self.1.lock().unwrap().push(format!("load:{}", self.0));
        Box::pin(std::future::ready(Ok(Vec::new())))
    }

    fn save<'a>(&'a self, _: &'a Session, _: &'a [Message]) -> BoxFuture<'a, Result<()>> {
        self.1.lock().unwrap().push(format!("save:{}", self.0));
        Box::pin(std::future::ready(Ok(())))
    }
}

#[tokio::test]
async fn test_history_provider_skip_when_load_messages_false() {
    let order = Order::default();
    let history = |name| History::new(Store(name, Arc::clone(&order)));
    let agent = FakeCopilot::usual().builder();
    let agent = agent.context_provider(history("skipped").write_only());
    let agent = agent.context_provider(history("active")).build().unwrap();
    in_time(agent.run("Hello").session(&Session::new()))
        .await
        .unwrap();
    let mut order = order.lock().unwrap().clone();
    order.sort();
    assert_eq!(order, ["load:active", "save:active", "save:skipped"]);
}

#[tokio::test]
async fn test_streaming_after_run_response_has_updates() {
    let (spy, _) = spied(&hello(), true).await;
    assert_eq!(spy.answers()[0].messages[0].text(), "Hello");
}

#[tokio::test]
async fn test_streaming_after_run_sets_empty_response_on_no_updates() {
    let (spy, _) = spied(&FakeCopilot::saying([idle()]), true).await;
    assert_eq!(spy.answers()[0].messages.len(), 0);
}

#[tokio::test]
async fn test_timeout_preserved_in_session_context_options() {
    let spy = Spy::default();
    let agent = FakeCopilot::usual().builder();
    let agent = agent.context_provider(spy.clone()).build().unwrap();
    let timeout = Some(Duration::from_mins(2));
    let options = CopilotOptions {
        timeout,
        ..CopilotOptions::default()
    };
    in_time(agent.run("Hello").value(options)).await.unwrap();
    assert_eq!(spy.0.lock().unwrap().timeout, timeout);
}

/// A hook that only the run has.
async fn hook_of_run(is_streamed: bool) {
    let deny = CopilotOptions::default().with_pre_tool_use(|_, _| {
        std::future::ready(Some(PreToolUseOutput {
            permission_decision: Some("deny".to_owned()),
            ..PreToolUseOutput::default()
        }))
    });
    let fake = FakeCopilot::saying([Step::Hook("bash", json!({})), idle().into()]);
    let agent = fake.agent();
    let run = run(agent.run("hello").value(deny), is_streamed);
    in_time(run).await.unwrap();
    let said = &fake.answer("0")["output"];
    assert_eq!(*said, json!({ "permissionDecision": "deny" }));
}

#[tokio::test]
async fn test_runtime_on_pre_tool_use_forwarded() {
    hook_of_run(false).await;
}

#[tokio::test]
async fn test_runtime_on_pre_tool_use_forwarded_streaming() {
    hook_of_run(true).await;
}

struct Skills;

impl ContextProvider for Skills {
    fn id(&self) -> &'static str {
        "tool-injector"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        turn.add_tool(tool("load_skill", &["skill_name"], |_| "Loaded".to_owned()));
        Box::pin(std::future::ready(Ok(())))
    }
}

/// The tools that Copilot gets for a new conversation.
async fn new_tools(
    change: fn(GitHubCopilotAgentBuilder) -> GitHubCopilotAgentBuilder,
    is_streamed: bool,
) -> Vec<String> {
    let fake = hello();
    let agent = change(fake.builder().context_provider(Skills));
    let agent = agent.build().unwrap();
    in_time(run(agent.run("Hello"), is_streamed)).await.unwrap();
    tool_names(&fake.created())
}

async fn resumed_tools(is_streamed: bool) -> Vec<String> {
    let fake = hello();
    let agent = fake.builder().context_provider(Skills).build().unwrap();
    let session = existing();
    let run = run(agent.run("Hello").session(&session), is_streamed);
    in_time(run).await.unwrap();
    assert_eq!(fake.sent("session.create").len(), 0);
    tool_names(&fake.resumed())
}

#[tokio::test]
async fn test_provider_tools_forwarded_to_session() {
    assert_eq!(new_tools(|agent| agent, false).await, ["load_skill"]);
}

#[tokio::test]
async fn test_provider_tools_merged_with_constructor_tools() {
    let own =
        |agent: GitHubCopilotAgentBuilder| agent.tools(tool("my_tool", &["x"], |_| String::new()));
    assert_eq!(new_tools(own, false).await, ["my_tool", "load_skill"]);
}

#[tokio::test]
async fn test_provider_tools_forwarded_in_streaming() {
    assert_eq!(new_tools(|agent| agent, true).await, ["load_skill"]);
}

#[tokio::test]
async fn test_provider_tools_forwarded_to_resume_session() {
    assert_eq!(resumed_tools(false).await, ["load_skill"]);
}

#[tokio::test]
async fn test_provider_tools_forwarded_to_resume_session_streaming() {
    assert_eq!(resumed_tools(true).await, ["load_skill"]);
}

/// A provider with a tool, and with middleware that refuses each call. The session can switch the middleware off.
#[derive(Clone)]
struct Policy {
    tool: Tool,
    asked: Arc<Mutex<usize>>,
}

struct Deny(Arc<Mutex<usize>>);

impl Middleware<ToolCall> for Deny {
    fn handle<'a>(
        &'a self,
        _: &'a mut ToolCall,
        _: Next<'a, ToolCall>,
    ) -> MiddlewareFuture<'a, ToolCall> {
        *self.0.lock().unwrap() += 1;
        let error = ToolError::message("Function policy denied the call");
        Box::pin(std::future::ready(Err(error)))
    }
}

impl Policy {
    fn new() -> Self {
        Self {
            tool: tool("provider_tool", &["value"], |_| "done".to_owned()),
            asked: Arc::default(),
        }
    }

    /// How often the tool and the middleware ran.
    fn counts(&self) -> (u32, usize) {
        (self.tool.call_count(), *self.asked.lock().unwrap())
    }
}

impl ContextProvider for Policy {
    fn id(&self) -> &'static str {
        "tool-policy"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        turn.add_tool(self.tool.clone());
        if !turn.session.contains("no-middleware") {
            turn.add_tool_middleware(Deny(Arc::clone(&self.asked)));
        }
        Box::pin(std::future::ready(Ok(())))
    }
}

const REFUSED: &str =
    "GitHubCopilotAgent does not support function middleware contributed by context providers.";

#[tokio::test]
async fn test_provider_function_middleware_rejected_before_sdk_session() {
    for (is_streamed, resumes) in [(false, false), (false, true), (true, false), (true, true)] {
        let (policy, fake) = (Policy::new(), FakeCopilot::usual());
        let agent = fake.builder().context_provider(policy.clone());
        let agent = agent.build().unwrap();
        let session = if resumes { existing() } else { Session::new() };
        let run = run(agent.run("Hello").session(&session), is_streamed);
        let error = in_time(run).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Middleware);
        assert!(error.message().starts_with(REFUSED));
        for method in ["session.create", "session.resume", "session.send"] {
            assert_eq!(fake.sent(method).len(), 0);
        }
        assert_eq!(policy.counts(), (0, 0));
    }
}

#[tokio::test]
async fn test_provider_function_middleware_checked_on_each_run() {
    for is_streamed in [false, true] {
        let policy = Policy::new();
        let call = calls("1", "provider_tool", &json!({ "value": "test" }));
        let fake = FakeCopilot::saying([call, idle()]);
        let agent = fake.builder().context_provider(policy.clone());
        let agent = agent.build().unwrap();
        let session = Session::new();
        session.set("no-middleware", true);
        in_time(agent.run("Hello").session(&session)).await.unwrap();
        assert_eq!(fake.answer("1")["resultType"], "success");

        session.remove("no-middleware");
        let run = run(agent.run("Hello again").session(&session), is_streamed);
        let error = in_time(run).await.unwrap_err();
        assert!(error.message().starts_with(REFUSED));
        assert_eq!(fake.sent("session.create").len(), 1);
        assert_eq!(fake.sent("session.resume").len(), 0);
        assert_eq!(fake.prompts(), ["Hello"]);
        assert_eq!(policy.counts(), (1, 0));
    }
}

/// The agent with a model client runs the same middleware.
#[tokio::test]
async fn test_provider_function_middleware_blocks_tool_with_agent() {
    for (is_streamed, resumes) in [(false, false), (false, true), (true, false), (true, true)] {
        let policy = Policy::new();
        let arguments = r#"{"value": "test"}"#;
        let call = FunctionCall::new("1", "provider_tool", arguments);
        let client = FakeClient::new([answer(vec![call.into()]), say("Done")]);
        let agent = ChatAgent::builder(client).provider(policy.clone());
        let agent = agent.build().unwrap();
        let session = if resumes { existing() } else { Session::new() };
        let run = agent.run("Hello").session(&session);
        let answer = if is_streamed {
            in_time(run.stream().finish()).await
        } else {
            in_time(run).await
        };
        let answer = answer.unwrap();
        let results: Vec<_> = contents(&answer.messages)
            .into_iter()
            .filter_map(Content::as_function_result)
            .collect();
        assert_eq!(results.len(), 1);
        let error = results[0].exception.as_deref().unwrap();
        assert!(error.contains("Function policy denied the call"));
        assert_eq!(policy.counts(), (0, 1));
    }
}
