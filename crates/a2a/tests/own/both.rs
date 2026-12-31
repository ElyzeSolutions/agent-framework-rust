//! The agent of this crate talks to the server of this crate.

use agent_framework_a2a::{A2AAgent, A2AExecutor, A2AServer, Answers};
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, Error, ErrorKind, UsageDetails,
};
use agent_framework_core::{RunRequest, Session};
use agent_framework_testkit::{Act, ActingAgent, Logs};

use crate::fake_agent::{FakeAgent, assistant, part};
use crate::remote::{background, follow, streamed, token_json, try_whole, user, whole, within};
use crate::site::Site;

async fn talk(agent: &FakeAgent, answers: Answers) -> (Site, A2AAgent) {
    let executor = A2AExecutor::builder(agent.clone()).build().unwrap();
    let site = Site::of(&A2AServer::builder(executor).answers(answers).build()).await;
    let there = A2AAgent::builder().url(&site.url).build().await.unwrap();
    (site, there)
}

#[tokio::test]
async fn a_whole_answer_comes_back() {
    for answers in [Answers::Tasks, Answers::Messages] {
        let messages = ["One", "Two"].map(|text| assistant(vec![Content::text(text)]));
        let (_site, there) = talk(&FakeAgent::answering(messages.into()), answers).await;
        let answer = whole(&there, RunRequest::new("Count")).await;
        assert!(answer.text().contains("One") && answer.text().contains("Two"));
    }
}

#[tokio::test]
async fn a_streamed_answer_comes_back_in_parts() {
    let parts = ["Pa", "r", "is"].map(|text| part(Some("m"), text));
    let (_site, there) = talk(&FakeAgent::streaming(parts.into()), Answers::Tasks).await;
    let (updates, answer) = streamed(&there, RunRequest::new("Capital?")).await;
    let texts: Vec<_> = updates.iter().map(AgentResponseUpdate::text).collect();
    let texts: Vec<_> = texts.iter().filter(|one| !one.is_empty()).collect();
    assert_eq!(texts, ["Pa", "r", "is"]);
    assert_eq!(answer.text(), "Paris");
}

/// An update without a part of the answer is no answer.
#[tokio::test]
async fn an_answer_that_comes_only_at_the_end_is_not_lost() {
    let only_counts = AgentResponseUpdate::new(vec![Content::usage(UsageDetails::new())]);
    for before in [AgentResponseUpdate::default(), only_counts] {
        let answer = AgentResponse::new(vec![assistant(vec![Content::text("Paris")])]);
        let agent = ActingAgent::new(Act::Both(vec![before], Box::new(answer)));
        let executor = A2AExecutor::builder(agent).build().unwrap();
        let site = Site::of(&A2AServer::builder(executor).build()).await;
        let there = A2AAgent::builder().url(&site.url).build().await.unwrap();
        let (_, answer) = streamed(&there, RunRequest::new("Capital?")).await;
        assert_eq!(answer.text(), "Paris");
    }
}

/// The answer of an agent that does not stream is not lost in a stream.
#[tokio::test]
async fn an_agent_with_whole_messages_answers_a_stream() {
    let agent = FakeAgent::saying("Paris");
    let executor = A2AExecutor::builder(agent).stream(false).build().unwrap();
    let site = Site::of(&A2AServer::builder(executor).build()).await;
    let there = A2AAgent::builder().url(&site.url).build().await.unwrap();
    let (_, answer) = streamed(&there, RunRequest::new("Capital?")).await;
    assert_eq!(answer.text(), "Paris");
}

#[tokio::test]
async fn a_conversation_stays_one() {
    let agent = FakeAgent::saying("Hi");
    let (_site, there) = talk(&agent, Answers::Tasks).await;
    let session = Session::new();
    for text in ["One", "Two"] {
        whole(&there, within(&session, text)).await;
    }
    let requests = agent.requests();
    let ids = [0, 1].map(|at: usize| requests[at].session.as_ref().unwrap().id().to_owned());
    assert_eq!(ids[0], ids[1]);
    assert_eq!(A2AAgent::conversation_id(&session), Some(ids[0].clone()));
}

#[tokio::test]
async fn files_arrive() {
    let agent = FakeAgent::answering(vec![assistant(vec![Content::data(b"out", "image/png")])]);
    let (_site, there) = talk(&agent, Answers::Tasks).await;
    let message = user(vec![
        Content::text("Look"),
        Content::data(b"in", "image/jpeg"),
    ]);
    let answer = whole(&there, RunRequest::new(message.clone())).await;
    assert_eq!(answer.messages[0].contents[0].type_name(), "data");
    let got = &agent.requests()[0].input[0];
    assert_eq!(got.contents.len(), 2);
    let uri = |content: &Content| serde_json::to_value(content).unwrap()["uri"].clone();
    assert_eq!(uri(&got.contents[1]), uri(&message.contents[1]));
}

#[tokio::test]
async fn a_task_in_the_background_is_found_again() {
    let (_site, there) = talk(&FakeAgent::saying("Done"), Answers::Tasks).await;
    let first = whole(&there, background("Work")).await;
    let Some(token) = first.continuation_token else {
        // The agent was fast.
        assert_eq!(first.text(), "Done");
        return;
    };
    let id = token_json(Some(&token))["task_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (_, answer) = streamed(&there, follow(&id)).await;
    assert_eq!(answer.text(), "Done");
}

/// The task has the question in its history. It is no answer.
#[tokio::test]
async fn an_empty_answer_does_not_repeat_the_question() {
    let agent = FakeAgent::answering(Vec::new());
    let (_site, there) = talk(&agent, Answers::Tasks).await;
    assert_eq!(whole(&there, RunRequest::new("Hello")).await.text(), "");
}

/// The log has the reason. The caller gets a general text.
#[tokio::test]
async fn a_failure_shows_no_secret() {
    let logs = Logs::start();
    for answers in [Answers::Tasks, Answers::Messages] {
        let agent = FakeAgent::failing(Error::new(ErrorKind::Agent, "key abc is wrong"));
        let (_site, there) = talk(&agent, answers).await;
        let shown = match try_whole(&there, RunRequest::new("Hello")).await {
            Ok(answer) => answer.text(),
            Err(error) => error.to_string(),
        };
        assert!(shown.contains("could not complete the request"), "{shown}");
        assert!(!shown.contains("abc"), "{shown}");
    }
    drop(logs);
}

/// The parts come faster than HTTP can send them.
#[tokio::test]
async fn a_long_stream_arrives() {
    let parts: Vec<_> = (0..2000).map(|_| part(Some("m"), "0123456789")).collect();
    let (_site, there) = talk(&FakeAgent::streaming(parts), Answers::Tasks).await;
    let (_, answer) = streamed(&there, RunRequest::new("Count")).await;
    assert_eq!(answer.text().len(), 20_000);
}

/// A type can have itself inside, more than one time.
#[test]
fn a_schema_that_names_itself_comes_to_an_end() {
    let one = serde_json::json!({"$ref": "#/$defs/T"});
    let schema = serde_json::json!({
        "$ref": "#/$defs/T",
        "$defs": {"T": {"anyOf": [one, one, one, {"type": "string"}]}},
    });
    let kinds = agent_framework_a2a::ValueKind::of_schema(&schema);
    assert_eq!(kinds, [agent_framework_a2a::ValueKind::Text]);
}
