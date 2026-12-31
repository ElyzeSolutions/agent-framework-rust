//! Agents whose work happens in another program: their saves wait for a check too.

use std::sync::{Arc, Mutex};

use agent_framework_agent::{
    ChatAgent, HistoryMode, Providers, SessionHistory, finish_run, with_middleware,
};
use agent_framework_core::types::{AgentResponse, ErrorKind, JsonMap, Message};
use agent_framework_core::{
    Agent, AgentContext, AgentExt, AgentInfo, AgentStream, FinishedTurn, History, MiddlewareSet,
    RunRequest, Session, Tool, ToolContext, Turn, from_fn,
};
use agent_framework_testkit::{
    Decision, FakeClient, checks_output, describe, in_time, saved_history,
};
use serde_json::json;

/// Calls its tool, if it has one, and answers "done".
struct Remote {
    info: AgentInfo,
    providers: Providers,
    tool: Option<Tool>,
    /// The history that each run got.
    seen: Arc<Mutex<Vec<Vec<String>>>>,
}

impl Remote {
    fn new(tool: Option<Tool>) -> Self {
        let history = History::new(SessionHistory::new());
        Self {
            info: AgentInfo::default(),
            providers: Providers::new(vec![Arc::new(history)]).unwrap(),
            tool,
            seen: Arc::default(),
        }
    }
}

impl Agent for Remote {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        let (providers, tool) = (self.providers.clone(), self.tool.clone());
        let seen = Arc::clone(&self.seen);
        with_middleware(self, request, move |request| {
            let (providers, tool) = (providers.clone(), tool.clone());
            let seen = Arc::clone(&seen);
            AgentStream::from_future(async move {
                let mut turn = Turn::default();
                turn.session = request.session.unwrap_or_default();
                turn.input = request.input;
                turn.values = request.values;
                let mode = HistoryMode::AtEnd;
                providers.before_run(&mut turn, mode).await?;
                let history = turn.context().iter().flat_map(|(_, list)| list);
                seen.lock().unwrap().push(describe(history));
                if let Some(tool) = tool {
                    let context = ToolContext {
                        values: turn.values.clone(),
                        ..ToolContext::default()
                    };
                    let task = JsonMap::from_iter([("task".to_owned(), json!("inner"))]);
                    tool.invoke(task, context).await.unwrap();
                }
                let answer = AgentResponse::new(vec![Message::assistant("done")]);
                let turn: FinishedTurn = turn.finish(answer);
                let answer = finish_run(&providers, turn).await?;
                Ok(AgentStream::from_response(answer))
            })
        })
    }
}

fn checked(decision: Decision) -> MiddlewareSet {
    MiddlewareSet::new().with_agent(checks_output(decision))
}

#[tokio::test]
async fn a_history_gets_only_what_a_check_allowed() {
    let good = |text: &str| vec!["user:text:hi".to_owned(), format!("assistant:text:{text}")];
    for (decision, expected) in [
        (Decision::Allow, good("done")),
        (Decision::Change("clean"), good("clean")),
        (Decision::Refuse("no"), vec![]),
    ] {
        for is_streamed in [false, true] {
            let (agent, session) = (Remote::new(None), Session::new());
            let run = agent.run("hi").session(&session);
            let run = run.middleware(checked(decision));
            let end = if is_streamed {
                in_time(run.stream().finish()).await
            } else {
                in_time(run).await
            };
            match decision {
                Decision::Refuse(_) => {
                    assert_eq!(end.unwrap_err().kind(), ErrorKind::Middleware);
                }
                _ => assert_eq!(end.unwrap().messages.len(), 1),
            }
            assert_eq!(describe(&saved_history(&session)), expected);
        }
    }
}

#[tokio::test]
async fn without_a_check_a_run_saves_at_once() {
    let (agent, session) = (Remote::new(None), Session::new());
    in_time(agent.run("hi").session(&session)).await.unwrap();
    assert_eq!(saved_history(&session).len(), 2);
}

/// Nobody refused what the inner agent said. Only the answer of the outer one does not go out.
#[tokio::test]
async fn an_agent_inside_of_a_tool_does_not_wait_for_the_outer_check() {
    /// Runs an agent with its own session, and gives it all values of the run.
    fn inside(agent: impl Agent + 'static, session: &Session) -> Tool {
        let (agent, session) = (Arc::new(agent), session.clone());
        let run = move |_: JsonMap, context: ToolContext| {
            let mut request = RunRequest::new("inner");
            request.session = Some(session.clone());
            request.values = context.values;
            let answer = agent.respond(request).finish();
            async move { answer.await.map(|answer| answer.text()) }
        };
        Tool::with_schema("inner", "", json!({ "type": "object" }), run)
    }

    let chat = ChatAgent::builder(FakeClient::default()).build().unwrap();
    for is_chat in [false, true] {
        let (outer, inner) = (Session::new(), Session::new());
        let tool = if is_chat {
            inside(chat.clone(), &inner)
        } else {
            inside(Remote::new(None), &inner)
        };
        let agent = Remote::new(Some(tool));
        let run = agent.run("hi").session(&outer);
        let run = run.middleware(checked(Decision::Refuse("no")));
        in_time(run).await.unwrap_err();
        assert_eq!(saved_history(&inner).len(), 2, "is_chat: {is_chat}");
        assert_eq!(saved_history(&outer), []);
    }
}

/// A middleware behind the check starts the agent again. The save of the first run still waits, and the second one knows it.
#[tokio::test]
async fn a_second_run_behind_a_check_knows_the_first_one() {
    let twice = from_fn(|context: &mut AgentContext, next| {
        Box::pin(async move {
            next.run(context).await?;
            context.response().await?;
            context.reply = None;
            next.run(context).await
        })
    });
    let (agent, session) = (Remote::new(None), Session::new());
    let set = checked(Decision::Refuse("no")).with_agent(twice);
    let run = agent.run("hi").session(&session).middleware(set);
    in_time(run).await.unwrap_err();
    in_time(agent.run("hi").session(&session)).await.unwrap();
    let first = vec!["user:text:hi".to_owned(), "assistant:text:done".to_owned()];
    assert_eq!(*agent.seen.lock().unwrap(), [vec![], first, vec![]]);
}
