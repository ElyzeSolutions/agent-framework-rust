//! Context providers around an agent that takes none itself.

use std::sync::{Arc, Mutex};

use agent_framework_agent::{ChatAgent, ProvidedAgent, SessionHistory};
use agent_framework_core::types::{Content, Error, ErrorKind, Message, Result, Role};
use agent_framework_core::{
    Agent, AgentExt as _, BoxFuture, ContextProvider, FinishedTurn, History, ToolCall, Turn,
    from_fn,
};
use agent_framework_testkit::{
    AgentReply, FakeClient, ScriptedAgent, check_passes_on, in_time, say,
};

/// Adds these messages, and counts the good runs.
#[derive(Default)]
struct Adds {
    messages: Vec<Message>,
    good_runs: Mutex<usize>,
}

impl ContextProvider for Adds {
    fn id(&self) -> &'static str {
        "adds"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        turn.add_messages("adds", self.messages.clone());
        turn.add_instructions("Be kind.");
        Box::pin(std::future::ready(Ok(())))
    }

    fn after_run<'a>(&'a self, _: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        *self.good_runs.lock().unwrap() += 1;
        Box::pin(std::future::ready(Ok(())))
    }
}

fn around(inner: &Arc<ScriptedAgent>, provider: &Arc<Adds>) -> ProvidedAgent {
    let next: Arc<dyn Agent> = Arc::<ScriptedAgent>::clone(inner);
    ProvidedAgent::new(next, vec![Arc::<Adds>::clone(provider)]).unwrap()
}

#[test]
fn a_host_finds_all_facts_of_the_agent_inside() {
    check_passes_on(|agent| ProvidedAgent::new(agent, vec![Arc::new(Adds::default())]).unwrap());
}

/// The agent takes the messages of a provider for new input, so a stored decision would count as a decision of the caller.
#[tokio::test]
async fn a_provider_cannot_answer_for_the_caller() {
    let call = Content::function_call("c-1", "pay", "{}");
    let question = Content::approval_request("q-1", call.clone());
    let decision = question.to_approval_response(true).unwrap();
    let result = Content::function_result("c-1", "paid");
    let provider = Arc::new(Adds {
        messages: vec![
            Message::new(Role::ASSISTANT, vec![call, question]),
            Message::new(Role::USER, vec![Content::text("note"), decision]),
            Message::tool(vec![result]),
        ],
        ..Adds::default()
    });
    let inner = ScriptedAgent::saying("inner", "done");
    in_time(around(&inner, &provider).run("Hello"))
        .await
        .unwrap();
    let input = inner.last_input();
    let kinds = input.iter().map(|message| &message.contents);
    let kinds: Vec<_> = kinds.flatten().map(Content::type_name).collect();
    assert_eq!(kinds, ["text", "text"]);
    let texts: Vec<_> = input.iter().map(Message::text).collect();
    assert_eq!(texts, ["note", "Hello"]);
}

#[tokio::test]
async fn a_failed_run_tells_the_providers_nothing() {
    let provider = Arc::new(Adds::default());
    let broken = AgentReply::Broken(Error::new(ErrorKind::Agent, "down"));
    let inner = ScriptedAgent::saying("inner", broken);
    let end = in_time(around(&inner, &provider).run("Hello")).await;
    assert_eq!(end.unwrap_err().message(), "down");
    assert_eq!(*provider.good_runs.lock().unwrap(), 0);
}

#[tokio::test]
async fn the_agent_gets_the_instructions_and_no_session_that_nobody_gave() {
    let provider = Arc::new(Adds::default());
    let inner = ScriptedAgent::saying("inner", "done");
    let agent = around(&inner, &provider);
    in_time(agent.run("Hello")).await.unwrap();
    let request = inner.requests().remove(0);
    assert!(request.session.is_none());
    assert_eq!(request.options.instructions, Some("Be kind.".into()));
    assert_eq!(*provider.good_runs.lock().unwrap(), 1);
}

#[test]
fn a_history_cannot_be_around_an_agent() {
    let next: Arc<dyn Agent> = ScriptedAgent::saying("inner", "done");
    let history = Arc::new(History::new(SessionHistory::new()));
    let error = ProvidedAgent::new(next, vec![history]).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("Give it to the agent itself."));
}

/// A rule for tools, for example one with security labels.
struct Rule;

impl ContextProvider for Rule {
    fn id(&self) -> &'static str {
        "rule"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        turn.add_tool_middleware(from_fn(|call: &mut ToolCall, next| {
            Box::pin(async move { next.run(call).await })
        }));
        Box::pin(std::future::ready(Ok(())))
    }
}

/// An agent that cannot ask the rule does not start.
#[tokio::test]
async fn middleware_needs_an_agent_that_runs_it() {
    let scripted = ScriptedAgent::saying("inner", "done");
    let next: Arc<dyn Agent> = Arc::<ScriptedAgent>::clone(&scripted);
    let agent = ProvidedAgent::new(next, vec![Arc::new(Rule)]).unwrap();
    let error = in_time(agent.run("Hello")).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Middleware);
    assert_eq!(scripted.requests().len(), 0);

    let chat = ChatAgent::builder(FakeClient::new([say("done")])).build();
    let agent = ProvidedAgent::new(Arc::new(chat.unwrap()), vec![Arc::new(Rule)]);
    let answer = in_time(agent.unwrap().run("Hello")).await.unwrap();
    assert_eq!(answer.text(), "done");
}
