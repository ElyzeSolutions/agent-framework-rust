//! The order of the middleware of an agent, of a run and of a provider.

use std::sync::{Arc, Mutex};

use agent_framework_agent::{ChatAgent, SessionHistory, with_middleware};
use agent_framework_core::types::{AgentResponse, FunctionCall, JsonMap, Message, Result};
use agent_framework_core::{
    Agent, AgentContext, AgentExt, AgentInfo, AgentStream, BoxFuture, ChatContext, ContextProvider,
    GateAnswer, History, MiddlewareSet, RunRequest, Session, Tool, ToolCall, ToolContext, ToolGate,
    Turn, from_fn,
};
use agent_framework_testkit::{
    FakeClient, answer, describe, in_time, results, saved_history, say, tool,
};
use futures_util::StreamExt as _;

#[tokio::test]
async fn a_middleware_of_the_run_works_around_the_one_of_a_provider() {
    struct Marks(Arc<Mutex<Vec<&'static str>>>);

    fn mark(
        name: &'static str,
        list: &Arc<Mutex<Vec<&'static str>>>,
    ) -> impl agent_framework_core::Middleware<ChatContext> + use<> {
        let list = Arc::clone(list);
        from_fn(move |context: &mut ChatContext, next| {
            list.lock().unwrap().push(name);
            Box::pin(async move { next.run(context).await })
        })
    }

    impl ContextProvider for Marks {
        fn id(&self) -> &'static str {
            "marks"
        }

        fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
            turn.add_chat_middleware(mark("provider", &self.0));
            Box::pin(std::future::ready(Ok(())))
        }
    }

    let list = Arc::default();
    let mut of_agent = MiddlewareSet::default();
    of_agent.chat.push(Arc::new(mark("agent", &list)));
    let mut of_run = MiddlewareSet::default();
    of_run.chat.push(Arc::new(mark("run", &list)));
    let agent = ChatAgent::builder(FakeClient::default()).middleware(of_agent);
    let agent = agent.provider(Marks(Arc::clone(&list))).build().unwrap();
    in_time(agent.run(Message::user("Hello")).middleware(of_run))
        .await
        .unwrap();
    assert_eq!(*list.lock().unwrap(), ["agent", "run", "provider"]);
}

/// Refuses each call of this tool.
struct Closed(&'static str);

impl ToolGate for Closed {
    fn check(&self, call: &ToolCall) -> GateAnswer {
        if call.tool().name() == self.0 {
            return GateAnswer::Refuse(format!("{} is closed", self.0));
        }
        GateAnswer::Pass
    }
}

impl ContextProvider for Closed {
    fn id(&self) -> &'static str {
        "closed"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        turn.add_tool_gate(Self(self.0));
        Box::pin(std::future::ready(Ok(())))
    }
}

/// The gates of the agent, of the run and of a provider all look at a call before a person hears of it.
#[tokio::test]
async fn a_gate_answers_a_call_that_needs_a_person() {
    let names = ["one", "two", "three"];
    let tools = names.map(|name| tool(name, &[], |_| "ran".to_owned()).needs_approval());
    let calls = names.map(|name| FunctionCall::new(name, name, "{}").into());
    let client = FakeClient::new([answer(calls.to_vec()), say("done")]);
    let agent = ChatAgent::builder(client)
        .tools(tools.clone())
        .middleware(MiddlewareSet::new().with_gate(Closed("one")))
        .provider(Closed("three"));
    let agent = agent.build().unwrap();
    let of_run = MiddlewareSet::new().with_gate(Closed("two"));
    let answer = in_time(agent.run("go").middleware(of_run)).await.unwrap();
    assert_eq!(answer.text(), "done");
    let expected = [
        ("one", "one is closed"),
        ("two", "two is closed"),
        ("three", "three is closed"),
    ];
    assert_eq!(results(&answer.messages), expected);
    assert!(tools.iter().all(|tool| tool.call_count() == 0));
}

/// The reader sees how far a tool is. The answer and the history do not.
#[tokio::test]
async fn the_progress_of_a_tool_is_only_for_the_reader() {
    let schema = serde_json::json!({"type": "object"});
    let slow = Tool::with_schema("slow", "", schema, |_: JsonMap, context: ToolContext| {
        context.progress.report("half");
        std::future::ready("ready")
    });
    let call = FunctionCall::new("c1", "slow", "{}").into();
    let client = FakeClient::new([answer(vec![call]), say("done")]);
    let agent = ChatAgent::builder(client)
        .tools(slow)
        .provider(History::new(SessionHistory::new()));
    let agent = agent.build().unwrap();
    let session = Session::new();
    let mut stream = agent.run("go").session(&session).stream();
    let mut seen = Vec::new();
    while let Some(update) = in_time(stream.next()).await {
        seen.extend(update.unwrap().progress);
    }
    let seen: Vec<_> = seen
        .iter()
        .map(|one| (one.call_id.as_str(), one.value.as_str().unwrap()))
        .collect();
    assert_eq!(seen, [("c1", "half")]);
    let answer = in_time(stream.finish()).await.unwrap();
    let said = [
        "assistant:function_call:c1",
        "tool:function_result:c1",
        "assistant:text:done",
    ];
    assert_eq!(describe(&answer.messages), said);
    let history = saved_history(&session);
    assert_eq!(describe(&history), [&["user:text:go"][..], &said].concat());
}

/// An agent whose work happens somewhere else.
struct Remote(AgentInfo);

impl Agent for Remote {
    fn info(&self) -> &AgentInfo {
        &self.0
    }

    fn tools(&self) -> Vec<Tool> {
        vec![tool("far", &[], |_| String::new())]
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        with_middleware(self, request, |_| {
            AgentStream::from_response(AgentResponse::default())
        })
    }
}

#[tokio::test]
async fn a_middleware_knows_the_tools_of_its_agent() {
    let list = Arc::<Mutex<Vec<String>>>::default();
    let copy = Arc::clone(&list);
    let looks = from_fn(move |context: &mut AgentContext, next| {
        let names = context.tools.iter().map(|tool| tool.name().to_owned());
        copy.lock().unwrap().extend(names);
        Box::pin(async move { next.run(context).await })
    });
    let set = MiddlewareSet::new().with_agent(looks);
    let near = ChatAgent::builder(FakeClient::default());
    let near = near.tools(tool("near", &[], |_| String::new()));
    let near = near.build().unwrap();
    in_time(near.run("hi").middleware(set.clone()))
        .await
        .unwrap();
    let far = Remote(AgentInfo::default());
    in_time(far.run("hi").middleware(set)).await.unwrap();
    assert_eq!(*list.lock().unwrap(), ["near", "far"]);
}
