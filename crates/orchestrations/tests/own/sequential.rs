//! Agents one after the other: questions of the agents, a restart, and who speaks.

use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Content, Message};
use agent_framework_orchestrations::{AgentRequestInfoResponse, SequentialBuilder};
use agent_framework_testkit::{FakeClient, ScriptedAgent, say};
use agent_framework_workflows::{CheckpointStorage as _, InMemoryCheckpointStorage};

use crate::common::{done, echo, outputs, pairs, streamed};
use crate::helpers::careful;

/// The question of an agent stops the line. The answer of the person goes only to this agent, also after a restart.
#[tokio::test]
async fn a_question_of_an_agent_goes_on_in_another_process() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let last = echo("last");
    let build = |last: &Arc<ScriptedAgent>| {
        let storage: Arc<InMemoryCheckpointStorage> = Arc::clone(&storage);
        let builder = SequentialBuilder::new([&careful("asks"), last]).checkpoints(storage);
        builder.build().unwrap()
    };
    let result = done(build(&last).run("send it".to_owned())).await;
    let request = result.requests()[0].clone();
    assert_eq!(last.runs(), 0);

    let question: Content = request.data.get().unwrap();
    let saved = storage.latest("Sequential").await.unwrap().unwrap();
    let run = build(&last).resume().checkpoint(saved.checkpoint_id);
    let answer = question.to_approval_response(true).unwrap();
    let events = streamed(run.answer(request.request_id, answer)).await;
    assert_eq!(outputs(&events), pairs(&[("last", "last reply")]));
    let seen = last.last_input();
    assert_eq!(seen.last().map(Message::text).unwrap(), "mail is sent");
}

/// The person asks for more, and the next agent sees only the good end.
#[tokio::test]
async fn a_person_can_ask_an_agent_again() {
    let writer = ScriptedAgent::new("writer", |run, _| format!("draft {run}"));
    let editor = echo("editor");
    let builder = SequentialBuilder::new([&writer, &editor]).last_answer_only();
    let workflow = builder.with_request_info_for([&writer]).build().unwrap();
    let first = done(workflow.run("write".to_owned())).await;
    let id = first.requests()[0].request_id.as_str();
    let more = AgentRequestInfoResponse::from_messages(["shorter"]);
    let second = done(workflow.resume().answer(id, more)).await;
    assert_eq!(editor.runs(), 0);
    let id = second.requests()[0].request_id.as_str();
    let good = AgentRequestInfoResponse::approve();
    done(workflow.resume().answer(id, good)).await;
    assert_eq!(writer.inputs(), [["write"], ["shorter"]]);
    assert_eq!(editor.inputs(), [["draft 2"]]);
}

/// A stream names the executor for each part.
#[tokio::test]
async fn a_stream_says_who_speaks() {
    let builder = SequentialBuilder::new([echo("one"), echo("two")]);
    let workflow = builder.output_from_all().build().unwrap();
    let events = streamed(workflow.run("hello".to_owned())).await;
    let expected = [("one", "one reply"), ("two", "two reply")];
    assert_eq!(outputs(&events), pairs(&expected));
}

/// The same agent in two places is a mistake, and so are two agents with one name.
#[test]
fn two_participants_cannot_be_the_same() {
    let agent = echo("one");
    let error = SequentialBuilder::new([&agent, &agent]).build();
    let error = error.unwrap_err();
    assert!(error.message().starts_with("Duplicate agent"), "{error}");
    let error = SequentialBuilder::new([echo("one"), echo("one")]).build();
    let error = error.unwrap_err();
    assert!(error.message().contains("one"), "{error}");
}

/// A team takes the agents as the program has them, without an `Arc` around each one.
#[tokio::test]
async fn a_team_takes_chat_agents() {
    let agent = |name: &str| {
        let client = FakeClient::new([say(format!("{name} reply"))]);
        ChatAgent::builder(client).name(name).build().unwrap()
    };
    let (one, two) = (agent("one"), agent("two"));
    let expected = [("one", "one reply"), ("two", "two reply")];
    for builder in [
        SequentialBuilder::new([&one, &two]),
        SequentialBuilder::new([agent("one"), agent("two")]),
    ] {
        let workflow = builder.output_from([&one, &two]).build().unwrap();
        let events = streamed(workflow.run("hello".to_owned())).await;
        assert_eq!(outputs(&events), pairs(&expected));
    }
}
