//! A workflow as an agent: what the tests of Microsoft do not cover.

use std::sync::Arc;

use agent_framework_agent::{AgentTool, ChatAgent, OwnKeys, SessionHistory};
use agent_framework_core::types::{
    AgentResponse, Content, Error, ErrorKind, FunctionResult, JsonMap, Message, Result,
};
use agent_framework_core::{
    Agent, AgentExt as _, AgentInfo, AgentStream, BoxFuture, ContextProvider, History,
    MiddlewareSet, RunRequest, Session, ToolCall, ToolContext, Turn, Values, from_fn,
};
use agent_framework_testkit::{Ears, FakeClient, in_time, saved_history};
use agent_framework_workflows::{
    AgentExecutor, CheckpointStorage as _, Context, Executor, FunctionWorkflow,
    InMemoryCheckpointStorage, RunCheckpoints, RunContext, RunValues, ShowSteps, Workflow,
    WorkflowAgent, WorkflowBuilder, WorkflowEvent,
};
use futures_util::StreamExt as _;
use serde_json::json;

/// Asks whether to go on, and tells the decision.
fn asking() -> Workflow {
    let build = Executor::builder("asks").on(|messages: Vec<Message>, ctx: Context| async move {
        ctx.ask_with_id::<_, bool>("go-on", messages.len().to_string());
        Ok(())
    });
    let build = build.on_answer(
        |seen: String, yes: bool, ctx: Context<(), String>| async move {
            ctx.output(format!("{seen} messages, {yes}"));
            Ok(())
        },
    );
    let start = build.build().unwrap();
    WorkflowBuilder::new(&start).name("asking").build().unwrap()
}

/// The answer of a person is often only a text.
fn yes() -> Content {
    FunctionResult::new("go-on", vec![Content::text("true")]).into()
}

async fn run(
    agent: &WorkflowAgent,
    input: impl Into<Message>,
    session: &Session,
) -> Result<String> {
    let input: Message = input.into();
    let run = agent.run(input).session(session);
    Ok(in_time(run.into_future()).await?.text())
}

/// The history of the session is not a part of the answer to a request.
#[tokio::test]
async fn a_conversation_goes_on_after_a_request() {
    let agent = asking().as_agent().build().unwrap();
    let session = Session::new();
    run(&agent, "first", &session).await.unwrap();
    let answer = run(&agent, yes(), &session).await.unwrap();
    assert_eq!(answer, "1 messages, true");
    assert_eq!(saved_history(&session).len(), 4);
    run(&agent, "second", &session).await.unwrap();
    let answer = run(&agent, yes(), &session).await.unwrap();
    assert_eq!(answer, "5 messages, true");
}

#[tokio::test]
async fn a_wrong_answer_leaves_the_request_and_the_history() {
    let agent = asking().as_agent().build().unwrap();
    let session = Session::new();
    run(&agent, "first", &session).await.unwrap();
    let error = run(&agent, "yes, please", &session).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AgentInvalidResponse);
    let unknown = FunctionResult::new("other", vec![Content::text("true")]);
    let error = run(&agent, Content::from(unknown), &session).await;
    assert!(error.unwrap_err().message().contains("other"));
    assert_eq!(saved_history(&session).len(), 2);
    let answer = run(&agent, yes(), &session).await.unwrap();
    assert_eq!(answer, "1 messages, true");
}

#[tokio::test]
async fn another_process_answers_from_a_checkpoint() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let build = || {
        let storage = Arc::<InMemoryCheckpointStorage>::clone(&storage);
        asking().as_agent().checkpoints(storage).build().unwrap()
    };
    in_time(build().run("first").into_future()).await.unwrap();
    let last = storage.latest("asking").await.unwrap().unwrap();
    let from = || RunCheckpoints::from(&*last.checkpoint_id);

    // Without an answer, the caller gets the open request again.
    let paused = in_time(build().run(()).value(from()).into_future()).await;
    let paused = paused.unwrap();
    let call = paused.messages[0].contents[0].as_function_call().unwrap();
    assert_eq!(call.call_id, "go-on");

    let resumed = in_time(build().run(yes()).value(from()).into_future()).await;
    let resumed = resumed.unwrap();
    assert_eq!(resumed.messages.len(), 1);
    assert_eq!(resumed.text(), "1 messages, true");
}

#[tokio::test]
async fn a_checkpoint_needs_a_storage() {
    let agent = asking().as_agent().build().unwrap();
    let run = agent.run("first").value(RunCheckpoints::from("some"));
    let error = in_time(run.into_future()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
    assert!(error.message().contains("storage"));
}

#[tokio::test]
async fn a_failed_workflow_says_that_it_cannot_go_on() {
    let handler = |_: Vec<Message>, _: Context| async { Err("broken".into()) };
    let start = Executor::function("fails", handler).unwrap();
    let workflow = WorkflowBuilder::new(&start).build().unwrap();
    let agent = workflow.as_agent().build().unwrap();
    let session = Session::new();
    run(&agent, "first", &session).await.unwrap_err();
    assert_eq!(saved_history(&session), []);
    let error = run(&agent, "second", &session).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Agent);
    assert!(error.message().contains("invalid state to restart"));
}

#[tokio::test]
async fn middleware_of_a_run_is_refused() {
    use agent_framework_core::{ChatContext, Middleware, MiddlewareFuture, Next};

    struct Guard;
    impl Middleware<ChatContext> for Guard {
        fn handle<'a>(
            &'a self,
            context: &'a mut ChatContext,
            next: Next<'a, ChatContext>,
        ) -> MiddlewareFuture<'a, ChatContext> {
            Box::pin(async move { next.run(context).await })
        }
    }

    let agent = asking().as_agent().build().unwrap();
    let mut middleware = MiddlewareSet::new();
    middleware.chat.push(Arc::new(Guard));
    let run = agent.run("first").middleware(middleware);
    let error = in_time(run.into_future()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
}

/// Shows the values that it gets.
struct Mirror(AgentInfo);

impl Agent for Mirror {
    fn info(&self) -> &AgentInfo {
        &self.0
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        let values = &request.values;
        let text = format!(
            "{} {:?} {}",
            json!(values.all_json()),
            values.get::<u8>(),
            values.get::<RunCheckpoints>().is_some() || values.get::<RunValues>().is_some(),
        );
        let answer = Message::assistant(text).into();
        AgentStream::from_response_with(
            answer,
            |answer: &agent_framework_core::types::AgentResponse| answer.to_updates(),
        )
    }
}

/// The checkpoints of the outer agent are not for a workflow inside of it.
#[tokio::test]
async fn values_reach_the_agents_and_checkpoints_do_not() {
    let name = Some("mirror".into());
    let mirror = Arc::new(Mirror(AgentInfo {
        id: "m".into(),
        name,
        description: None,
    }));
    let inner = WorkflowBuilder::new(&mirror).name("inner").build().unwrap();
    let inner = Arc::new(inner.as_agent().build().unwrap());
    let outer = WorkflowBuilder::new(&inner).name("outer").build().unwrap();
    let agent = outer.as_agent().build().unwrap();
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let checkpoints = RunCheckpoints::default().storage(storage);
    let values = RunValues::new().with("tenant", "north");
    let run = agent.run("Hi").value(checkpoints).value(values).value(7_u8);
    let answer = in_time(run.into_future()).await.unwrap();
    assert_eq!(answer.text(), r#"{"tenant":"north"} Some(7) false"#);
}

/// A dropped stream ends the workflow, and the session is free again.
#[tokio::test]
async fn a_dropped_stream_ends_the_run() {
    use futures_util::StreamExt as _;

    let handler = |_: Vec<Message>, ctx: Context<(), String>| -> BoxFuture<'static, _> {
        Box::pin(async move {
            ctx.output("first".to_owned());
            ctx.flush().await;
            std::future::pending::<()>().await;
            Ok(())
        })
    };
    let start = Executor::function("waits", handler).unwrap();
    let workflow = WorkflowBuilder::new(&start).build().unwrap();
    let agent = workflow.as_agent().build().unwrap();
    let session = Session::new();
    let mut stream = agent.run("Hi").session(&session).stream();
    let update = in_time(stream.next()).await.unwrap().unwrap();
    assert_eq!(update.text(), "first");
    drop(stream);
    assert_eq!(
        workflow.status(),
        agent_framework_workflows::RunState::Cancelled
    );
    assert!(session.begin_run().is_ok());
    assert_eq!(saved_history(&session), []);
}

#[tokio::test]
async fn another_session_cannot_answer_my_question() {
    let agent = asking().as_agent().build().unwrap();
    let owner = Session::new();
    run(&agent, "first", &owner).await.unwrap();
    let foreign = run(&agent, yes(), &Session::new()).await.unwrap_err();
    assert_eq!(foreign.kind(), ErrorKind::AgentInvalidRequest, "{foreign}");
    let nobody = in_time(agent.run(yes()).into_future()).await;
    nobody.unwrap_err();
    let streamed = agent.run(yes()).session(&Session::new()).stream();
    in_time(streamed.finish()).await.unwrap_err();
    assert_eq!(
        run(&agent, yes(), &owner).await.unwrap(),
        "1 messages, true"
    );
    // Now nothing is open, so another session can start.
    run(&agent, "second", &Session::new()).await.unwrap();
}

/// A checkpoint knows the session too, so a restart is no way around the rule.
#[tokio::test]
async fn another_session_cannot_answer_from_my_checkpoint() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let build = || {
        let storage = Arc::<InMemoryCheckpointStorage>::clone(&storage);
        asking().as_agent().checkpoints(storage).build().unwrap()
    };
    let owner = Session::new();
    run(&build(), "first", &owner).await.unwrap();
    let last = storage.latest("asking").await.unwrap().unwrap();
    let go_on = |session: &Session| {
        let agent = build();
        let run = agent.run(yes()).session(session);
        let checkpoint = RunCheckpoints::from(&*last.checkpoint_id);
        let run = run.value(checkpoint).into_future();
        async move { in_time(run).await }
    };
    let foreign = go_on(&Session::new()).await.unwrap_err();
    assert_eq!(foreign.kind(), ErrorKind::AgentInvalidRequest, "{foreign}");
    let answer = go_on(&Session::with_id(owner.id())).await.unwrap();
    assert_eq!(answer.text(), "1 messages, true");
}

/// A provider with a rule for tools, for example one with security labels.
struct Rule;

impl ContextProvider for Rule {
    fn id(&self) -> &'static str {
        "rule"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        turn.add_tool_middleware(from_fn(|call: &mut ToolCall, next| {
            Box::pin(async move { next.run(call).await })
        }));
        Box::pin(async { Ok(()) })
    }
}

/// Nothing would ask the rule, so the workflow does not start.
#[tokio::test]
async fn a_provider_with_middleware_is_an_error() {
    let agent = asking().as_agent().provider(Rule).build().unwrap();
    let error = run(&agent, "first", &Session::new()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Middleware);
    assert!(error.to_string().contains("no place for the middleware"));
}

/// The reader learns about each step of this workflow, also about the one that fails, and the answer stays the same.
#[tokio::test]
async fn a_reader_can_ask_for_the_steps() {
    let echo = |name: &str| {
        let work = |messages: Vec<Message>, ctx: Context<Vec<Message>, String>| async move {
            if messages.iter().any(|message| message.text() == "fail") {
                return Err(Error::new(ErrorKind::Agent, "it failed").into());
            }
            ctx.output("done".to_owned());
            Ok(())
        };
        Executor::function(name, work).unwrap()
    };
    let inner = WorkflowBuilder::new(echo("inside")).name("inner").build();
    let inner = inner.unwrap().as_agent().build().unwrap();
    let start = AgentExecutor::new(Arc::new(inner)).id("outside");
    let start = start.build().unwrap();
    let flow = WorkflowBuilder::new(&start).name("outer").build().unwrap();
    let agent = flow.as_agent().build().unwrap();

    for (input, asks, expected) in [
        ("go", false, vec![]),
        (
            "go",
            true,
            vec!["executor_invoked outside", "executor_completed outside"],
        ),
        (
            "fail",
            true,
            vec!["executor_invoked outside", "executor_failed outside"],
        ),
    ] {
        let mut run = agent.run(input);
        if asks {
            run = run.value(ShowSteps);
        }
        let mut stream = run.stream();
        let mut seen = Vec::new();
        while let Some(update) = in_time(stream.next()).await {
            let Ok(update) = update else { break };
            if let Some(event) = update.raw.get::<WorkflowEvent>() {
                assert_eq!(update.contents, []);
                seen.push(format!("{} {}", event.name(), event.executor_id().unwrap()));
            }
        }
        assert_eq!(seen, expected);
        if input == "go" {
            let answer = in_time(stream.finish()).await.unwrap();
            assert_eq!(answer.text(), "done");
            assert_eq!(answer.messages.len(), 1);
            assert!(answer.raw.get::<WorkflowEvent>().is_none());
        }
    }
}

/// A workflow, a clone of it and each agent around it have the same memory.
#[test]
fn an_agent_of_a_workflow_names_all_that_it_remembers() {
    let inner = asking();
    let agent = Arc::new(inner.as_agent().build().unwrap());
    assert!(agent.keeps_state());
    assert_eq!(agent.state_ids(), inner.state_ids());
    let again = inner.clone().as_agent().build().unwrap();
    assert_eq!(agent.state_ids(), again.state_ids());
    assert_ne!(agent.state_ids(), asking().state_ids());

    // Two graphs that share nothing but the inner workflow.
    let outer = [(); 2].map(|()| {
        let inner: Arc<dyn Agent> = Arc::<WorkflowAgent>::clone(&agent);
        WorkflowBuilder::new(&inner).build().unwrap()
    });
    let [one, two] = outer.map(|one| one.state_ids());
    let shared: Vec<_> = one.iter().filter(|memory| two.contains(memory)).collect();
    assert_eq!(shared, agent.state_ids().iter().collect::<Vec<_>>());

    let function = async |text: String, _: RunContext| Ok(text);
    let function = FunctionWorkflow::builder("echo", function).build();
    let agents = [(); 2].map(|()| function.as_agent().build().unwrap());
    assert!(agents[0].keeps_state());
    assert_eq!(agents[0].state_ids(), agents[1].state_ids());
}

/// Keeps in the session whose memories it reads, as the memory of a vector store does.
struct Memory(&'static str);

impl ContextProvider for Memory {
    fn id(&self) -> &str {
        self.0
    }
}

/// `AG-UI` writes the state of a screen into each key that the agent does not name. The agents inside can share the session.
#[test]
fn an_agent_of_a_workflow_names_the_keys_of_all_providers() {
    let writer = ChatAgent::builder(FakeClient::default()).name("writer");
    let writer = writer.provider(Memory("inner memory"));
    let writer = writer.provider(History::new(SessionHistory::with_id("inner notes")));
    let writer: Arc<dyn Agent> = Arc::new(writer.build().unwrap());
    let workflow = WorkflowBuilder::new(&writer).build().unwrap();
    let agent = workflow.as_agent().provider(Memory("memory"));
    let agent = agent.provider(History::new(SessionHistory::with_id("notes")));
    let agent = agent.build().unwrap();
    for key in ["memory", "inner memory"] {
        let keys = agent.provider_keys();
        assert!(keys.contains(&key.to_owned()), "{keys:?}");
    }
    assert_eq!(agent.history_keys(), ["inner notes", "notes"]);
}

/// An agent with approvals and the handle of a service in the session.
#[derive(Default)]
struct Holds(AgentInfo);

impl Agent for Holds {
    fn info(&self) -> &AgentInfo {
        &self.0
    }

    fn respond(&self, _: RunRequest) -> AgentStream {
        AgentStream::from_response(AgentResponse::default())
    }

    fn session_keys(&self) -> Vec<String> {
        vec!["service handle".to_owned()]
    }

    fn approval_keys(&self) -> Vec<String> {
        vec!["approvals".to_owned()]
    }
}

/// With them, a screen could write an approval of a person, or choose the conversation of the service. Also from an inner workflow.
#[test]
fn an_agent_of_a_workflow_names_the_approvals_and_handles_inside() {
    let holds: Arc<dyn Agent> = Arc::new(Holds::default());
    let agent = WorkflowBuilder::new(&holds).build().unwrap().as_agent();
    let agent = agent.build().unwrap();
    assert_eq!(agent.approval_keys(), ["approvals"]);
    assert_eq!(agent.session_keys(), ["service handle"]);

    let inner: Arc<dyn Agent> = Arc::new(agent);
    let outer = WorkflowBuilder::new(&inner).build().unwrap().as_agent();
    let outer = outer.build().unwrap();
    assert_eq!(outer.approval_keys(), ["approvals"]);
    assert_eq!(outer.session_keys(), ["service handle"]);
}

/// Most agents have the same key for their approvals. The agent inside has a session of its own, so the two never meet.
#[tokio::test]
async fn a_workflow_as_a_tool_shares_the_session_of_an_agent_with_the_same_approval_key() {
    let holds: Arc<dyn Agent> = Arc::new(Holds::default());
    let agent = WorkflowBuilder::new(&holds).build().unwrap().as_agent();
    let tool = AgentTool::new(agent.build().unwrap()).name("ask");
    let tool = tool.shares_session().build().unwrap();
    let keys = OwnKeys::default().with_approvals(["approvals"]);
    let context = ToolContext {
        session: Some(Session::new()),
        values: Values::new().with(keys),
        ..ToolContext::default()
    };
    let arguments = JsonMap::from_iter([("task".to_owned(), "Hello".into())]);
    in_time(tool.invoke(arguments, context)).await.unwrap();
}

/// The program can give the session of the caller to an executor. The workflow holds it until its end, so its approvals and handles
/// never reach the agent inside.
#[tokio::test]
async fn an_agent_inside_cannot_work_in_the_session_of_the_caller() {
    let client = FakeClient::default();
    let writer = ChatAgent::builder(client.clone()).name("writer");
    let session = Session::new();
    let executor = AgentExecutor::new(Arc::new(writer.build().unwrap()));
    let executor = executor.session(&session).build().unwrap();
    let workflow = WorkflowBuilder::new(&executor).build().unwrap();
    let agent = workflow.as_agent().build().unwrap();
    let error = run(&agent, "hello", &session).await.unwrap_err();
    assert!(error.to_string().contains("did not end"), "{error}");
    assert_eq!(client.calls(), 0);
}

#[tokio::test]
async fn a_provider_hears_of_a_failed_run() {
    let ears = Ears::default();
    let agent = asking().as_agent().provider(ears.clone()).build().unwrap();
    let session = Session::new();
    run(&agent, "first", &session).await.unwrap();
    run(&agent, "yes, please", &session).await.unwrap_err();
    let expected = ["first: good", "yes, please: AgentInvalidResponse"];
    assert_eq!(ears.lines(), expected);
}
