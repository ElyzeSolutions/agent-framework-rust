//! `SampleSmokeTest.cs`: teams that work as one agent, with more than one question in the same session.

use std::sync::Arc;

use agent_framework_core::types::{Content, Message, Role};
use agent_framework_core::{AgentExt as _, ChatRequest, Session};
use agent_framework_orchestrations::{
    ConcurrentBuilder, GroupChatBuilder, RoundRobinManager, SequentialBuilder,
};
use agent_framework_testkit::{FakeClient, Reply, ScriptedAgent, answer, in_time};
use agent_framework_workflows::Workflow;

use crate::common::{outputs, pairs, streamed};
use crate::handoff::{hands, received, team};

const HELLO: &str = "Hello World!";

/// Says the last thing that it heard.
fn echo(name: &str, prefix: &'static str) -> Arc<ScriptedAgent> {
    let own = name.to_owned();
    ScriptedAgent::new(name, move |_, request| {
        let last = request.input.last().map(Message::text);
        let text = format!("{prefix}{}", last.unwrap_or_default());
        Message::assistant(text).with_author(&own)
    })
}

/// Who says what in each turn. All turns are in one session.
async fn talk(workflow: &Workflow, inputs: &[&str]) -> Vec<Vec<(String, String)>> {
    let agent = workflow.as_agent().name("team").build().unwrap();
    let session = Session::new();
    let mut turns = Vec::new();
    for input in inputs {
        let answer = in_time(agent.run(*input).session(&session)).await.unwrap();
        let said = answer.messages.iter().filter(|one| !one.text().is_empty());
        let said = said.map(|one| (one.author_name.clone().unwrap(), one.text()));
        turns.push(said.collect());
    }
    turns
}

/// Two rounds of a group in which one agent greets and the other one repeats it.
fn greeting() -> Workflow {
    let hello = Message::assistant(HELLO).with_author("HelloAgent");
    let hello = ScriptedAgent::saying("HelloAgent", hello);
    let group = GroupChatBuilder::new([hello, echo("echo", "You said: ")]);
    let group = group.manager(RoundRobinManager::new).max_rounds(2);
    group.output_from_all().build().unwrap()
}

#[tokio::test]
async fn test_run_sample_step6_async() {
    let events = streamed(greeting().run("Start".to_owned())).await;
    let said = outputs(&events);
    let expected = pairs(&[("HelloAgent", HELLO), ("echo", "You said: Hello World!")]);
    assert_eq!(said[..2], expected);
}

#[tokio::test]
async fn test_run_sample_step7_async() {
    let workflow = greeting();
    let expected = pairs(&[("HelloAgent", HELLO), ("echo", "You said: Hello World!")]);
    // Each time with a new session.
    for _ in 0..2 {
        let turns = talk(&workflow, &["Start"]).await;
        assert_eq!(turns[0][..2], expected);
    }
}

#[tokio::test]
async fn test_run_sample_step10_async() {
    let workflow = SequentialBuilder::new([echo("Echo", "")]).build().unwrap();
    let turns = talk(&workflow, &["1", "2", "3"]).await;
    let expected = ["1", "2", "3"].map(|input| pairs(&[("Echo", input)]));
    assert_eq!(turns, expected);
}

#[tokio::test]
async fn test_run_sample_step11_async() {
    let team = ConcurrentBuilder::new([echo("Echo1", ""), echo("Echo2", "")]);
    let turns = talk(&team.build().unwrap(), &["1", "2", "3"]).await;
    let expected = ["1", "2", "3"].map(|input| pairs(&[("Echo1", input), ("Echo2", input)]));
    assert_eq!(turns, expected);
}

/// A model that says the last text of a person after its number, and then gives the conversation away.
fn numbered(number: usize, next: Option<&'static str>) -> FakeClient {
    let reply = move |request: &ChatRequest| {
        let messages: Vec<_> = request.messages.visible().collect();
        let mut asked = messages.iter().filter(|one| one.role == Role::USER);
        let text = format!("{number}:{}", asked.next_back().unwrap().text());
        let hand = next.map(|next| hands(next, &format!("call-{}", messages.len())));
        answer([Content::text(text)].into_iter().chain(hand).collect())
    };
    FakeClient::new([(); 3].map(|()| Reply::decide(reply)))
}

/// The start agent has the first word after each question. An answer with a call of a tool stays inside, as in Python. .NET shows its
/// text too.
#[tokio::test]
async fn test_run_sample_step12_async() {
    let (first, second) = (numbered(1, Some("Echo2")), numbered(2, None));
    let builder = team([("Echo1", &first), ("Echo2", &second)]);
    let is_last = |one: &Message| one.author_name.as_deref() == Some("Echo2");
    let builder = builder.termination_condition(move |all| all.last().is_some_and(is_last));
    let turns = talk(&builder.build().unwrap(), &["1", "2", "3"]).await;
    let expected = ["2:1", "2:2", "2:3"].map(|text| pairs(&[("Echo2", text)]));
    assert_eq!(turns, expected);
    for (request, said) in ["1:1", "1:2", "1:3"].into_iter().enumerate() {
        let heard = received(&second, request);
        assert_eq!(heard.last().unwrap().text(), said);
    }
}
