//! Callers that send too much, and what the log says of them.

use agent_framework_a2a::{A2AExecutor, A2AServer, Answers, ArtifactWriter};
use agent_framework_core::types::{Error, ErrorKind};
use serde_json::json;

use crate::events::{context, events, results};
use crate::fake_agent::{FakeAgent, part};
use crate::logs::Logs;
use crate::remote::in_time;
use crate::site::{Site, parts, text};

async fn site(agent: &FakeAgent) -> Site {
    let executor = A2AExecutor::builder(agent.clone()).build().unwrap();
    let server = A2AServer::builder(executor).answers(Answers::Messages);
    Site::of(&server.build()).await
}

#[tokio::test]
async fn a_long_message_arrives_and_one_that_is_too_long_does_not() {
    let agent = FakeAgent::saying("Hi");
    let site = site(&agent).await;
    let long = "x".repeat(5_000_000);
    site.result("", "SendMessage", &text(&long)).await;
    assert_eq!(agent.requests()[0].input[0].text().len(), long.len());
    let too_long = json!({"jsonrpc": "2.0", "id": 1, "method": "SendMessage",
        "params": text(&"x".repeat(11_000_000))});
    // The server can close the connection before it has read everything.
    let client = reqwest::Client::new();
    let request = client.post(&site.url).header("a2a-version", "1.0");
    let request = request.header("content-type", "application/json");
    let answer = in_time(request.body(too_long.to_string()).send()).await;
    assert!(answer.map_or(true, |answer| !answer.status().is_success()));
    assert_eq!(agent.requests().len(), 1);
}

#[tokio::test]
async fn deep_json_and_many_parts_do_not_break_the_server() {
    let agent = FakeAgent::saying("Hi");
    let site = site(&agent).await;
    let deep = "[".repeat(100_000) + &"]".repeat(100_000);
    let body = text("Hello").to_string().replace("\"Hello\"", &deep);
    let client = reqwest::Client::new();
    let request = client.post(format!("{}/message:send", site.url));
    let request = request.header("content-type", "application/json");
    let answer = in_time(request.body(body).send()).await.unwrap();
    assert!(!answer.status().is_success());
    assert_eq!(agent.requests().len(), 0);
    let many: Vec<_> = (0..50_000).map(|_| json!({"text": "x"})).collect();
    site.result("", "SendMessage", &parts(&json!(many))).await;
    assert_eq!(agent.requests().len(), 1);
}

/// The log names what went wrong. It does not have what people wrote.
#[tokio::test]
async fn the_log_has_no_message() {
    let agent = FakeAgent::failing(Error::new(ErrorKind::Agent, "The model is away"));
    let executor = A2AExecutor::builder(agent).build().unwrap();
    let logs = Logs::start();
    let mut context = context("My secret");
    context.metadata = crate::remote::metadata(json!({"key": "My secret"}));
    events(&executor, context).await;
    let lines = logs.lines();
    assert!(
        lines
            .iter()
            .any(|(_, line)| line.split_whitespace().any(|word| word == "Agent"))
    );
    let private = ["secret", "The model is away"];
    assert!(
        lines
            .iter()
            .all(|(_, line)| !private.iter().any(|text| line.contains(text)))
    );
}

/// Each part waits for the next one, so a writer with marks holds only one.
#[tokio::test]
async fn a_long_stream_with_marks_is_whole() {
    let updates = (0..5000).map(|at| part(Some("m"), &format!("{at} ")));
    let agent = FakeAgent::streaming(updates.collect());
    let executor = A2AExecutor::builder(agent).stream(true);
    let executor = executor.events(|| ArtifactWriter::new().with_last_marks());
    let events = events(&executor.build().unwrap(), context("Count")).await;
    let results = results(&events);
    assert_eq!(results.len(), 5000);
    let marked = results.iter().filter(|one| one.last_chunk == Some(true));
    assert_eq!(marked.count(), 1);
    assert_eq!(results[4999].last_chunk, Some(true));
}
