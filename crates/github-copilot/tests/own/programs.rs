//! A program that ends, or that says strange things.

use agent_framework_core::types::ErrorKind;
use agent_framework_core::{AgentExt, Session};
use agent_framework_github_copilot::ProgramOptions;
use agent_framework_testkit::in_time;
use serde_json::json;

use crate::common::{FakeCopilot, Step, delta, event, idle, message, program};

fn turn(text: &str) -> Vec<Step> {
    vec![message(text).into(), idle().into()]
}

#[tokio::test]
async fn a_program_that_ends_in_the_middle_is_an_error_and_starts_again() {
    let fake = FakeCopilot::new([vec![delta("Hel").into(), Step::End], turn("Hello!")]);
    let agent = fake.agent();
    let session = Session::new();
    let error = in_time(agent.run("Hi").session(&session)).await;
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Agent);
    assert!(error.message().contains("ended before"), "{error}");
    fake.until(|fake| fake.living() == 0).await;

    let answer = in_time(agent.run("Hi").session(&session)).await.unwrap();
    assert_eq!(answer.text(), "Hello!");
    assert_eq!(fake.commands().len(), 2);
    assert_eq!(fake.resumed()["sessionId"], session.service_id().unwrap());
}

#[tokio::test]
async fn the_program_ends_with_the_last_copy_of_the_agent() {
    let fake = FakeCopilot::usual();
    let agent = fake.agent();
    let copy = agent.clone();
    in_time(agent.run("Hi")).await.unwrap();
    drop(agent);
    in_time(copy.run("Hi")).await.unwrap();
    assert_eq!(fake.living(), 1);
    drop(copy);
    fake.until(|fake| fake.living() == 0).await;
    assert_eq!(fake.commands().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_program_that_does_not_answer_at_the_start_is_an_error() {
    for method in ["connect", "status.get"] {
        let fake = FakeCopilot::usual().silent(method);
        let agent = fake.agent();
        let error = agent.start().await.unwrap_err();
        assert!(error.message().contains("does not answer"), "{error}");
        fake.until(|fake| fake.living() == 0).await;
        assert!(!agent.is_started().await);
    }
}

#[tokio::test]
async fn a_message_has_a_limit() {
    let run = async |length: usize| {
        let fake = FakeCopilot::new([turn(&"a".repeat(length))]);
        let options = ProgramOptions {
            max_message_bytes: Some(5000),
            ..program()
        };
        let agent = fake.builder().program(options).build().unwrap();
        let answer = in_time(agent.run("Hi")).await;
        let is_alive = fake.living() == 1;
        if answer.is_err() {
            fake.until(|fake| fake.living() == 0).await;
        }
        (answer, is_alive)
    };
    let (answer, is_alive) = run(4000).await;
    assert_eq!(answer.unwrap().text().len(), 4000);
    assert!(is_alive);
    let (answer, _) = run(6000).await;
    assert_eq!(answer.unwrap_err().kind(), ErrorKind::Agent);
}

/// A length that is only said costs nothing, and nobody waits for it.
#[tokio::test]
async fn strange_heads_end_the_program() {
    let huge = format!("Content-Length: {}\r\n\r\n{{", u64::MAX);
    let heads = [
        huge,
        "Content-Length: 99999999999\r\n\r\n{".to_owned(),
        "Content-Length: many\r\n\r\n{}".to_owned(),
        "a".repeat(100_000),
    ];
    for head in heads {
        let fake = FakeCopilot::saying([Step::Raw(head.into_bytes())]);
        let error = in_time(fake.agent().run("Hi")).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Agent);
        fake.until(|fake| fake.living() == 0).await;
    }
}

#[tokio::test]
async fn events_that_nobody_knows_do_not_end_a_run() {
    let mut steps: Vec<Step> = vec![
        event("news.from.the.future", &json!({ "a": [1] })).into(),
        event("assistant.message_delta", &json!([1, 2])).into(),
        event("tool.execution_progress", &json!("text")).into(),
    ];
    steps.extend(turn("Done."));
    let fake = FakeCopilot::new([steps]);
    let answer = in_time(fake.agent().run("Hi")).await.unwrap();
    assert_eq!(answer.text(), "Done.");
}

/// Then nobody can tell which run an event belongs to, so all of them count.
#[tokio::test]
async fn a_program_that_gives_its_messages_no_id_works_too() {
    let fake = FakeCopilot::usual().without_ids();
    let answer = in_time(fake.agent().run("Hi")).await.unwrap();
    assert_eq!(answer.text(), "Test response");
}

/// Both sides write more than a pipe holds.
#[tokio::test]
async fn long_messages_in_both_directions_do_not_block() {
    let long = "a".repeat(300_000);
    let fake = FakeCopilot::new([turn(&long)]);
    let answer = in_time(fake.agent().run(long.as_str())).await.unwrap();
    assert_eq!(answer.text(), long);
    assert_eq!(fake.prompts(), [long]);
}
