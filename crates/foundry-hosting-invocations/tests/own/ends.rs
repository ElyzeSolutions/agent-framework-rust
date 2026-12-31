//! A turn that ends in another way than the agent wants.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::StopToken;
use agent_framework_core::types::{Content, MergeMode};
use agent_framework_foundry_hosting::{FoundryServer, HostConfig, MemoryStateStores};
use agent_framework_testkit::{Act, ActingAgent, agent_update, in_time, text_updates};
use serde_json::json;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

use super::container;
use crate::support::sessions::Sessions;
use crate::support::{Caller, Reader, local, until};

fn with_sessions(agent: &ActingAgent, sessions: &Sessions) -> Caller {
    let host = container(agent.clone(), &MemoryStateStores::new());
    Caller::local(host.sessions(Arc::new(sessions.clone())))
}

#[tokio::test]
async fn an_agent_that_panics_is_a_failure_and_frees_its_session() {
    for is_stream in [false, true] {
        let sessions = Sessions::default();
        let agent = ActingAgent::new(Act::Panic).then(Act::say("ok"));
        let caller = with_sessions(&agent, &sessions);
        caller.say("hello", is_stream).await.assert_broken();
        assert_eq!(sessions.state("session", "runs"), Some(json!(1)));
        assert_eq!(caller.say("hello", is_stream).await.status, 200);
        assert_eq!(sessions.state("session", "runs"), Some(json!(2)));
    }
}

/// A caller that reads nothing holds a run without end, and its updates do not fill the memory.
#[tokio::test]
async fn a_slow_reader_stops_the_agent() {
    let update = text_updates("msg-1", &["word "]).remove(0);
    let agent = ActingAgent::new(Act::Endless(Box::new(update)));
    let sessions = Sessions::default();
    let caller = with_sessions(&agent, &sessions);
    let body = json!({"messages": "hello", "stream": true});
    let mut reader = Reader::new(caller.open(&body).await);
    reader.next().await.unwrap();
    until(|| agent.sent() > 10).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let sent = agent.sent();
    assert!(sent < 100, "{sent}");
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(agent.sent(), sent);
    drop(reader);
    until(|| !sessions.saved().is_empty()).await;
    assert_eq!(agent.open_runs(), 0);
}

/// The service stops the container in the middle of a stream.
#[tokio::test]
async fn the_end_of_the_server_saves_the_open_turns() {
    let agent = ActingAgent::new(Act::Wait(text_updates("msg-1", &["partial"])));
    let sessions = Sessions::default();
    let host = container(agent.clone(), &MemoryStateStores::new());
    let host = host.sessions(Arc::new(sessions.clone()));
    let config = HostConfig {
        shutdown_timeout: Duration::from_millis(200),
        ..local()
    };
    let server = FoundryServer::from(config).with(host).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let stop = StopToken::new();
    let serving = {
        let stop = stop.clone();
        tokio::spawn(async move { server.serve(listener, &stop).await })
    };
    let mut caller = TcpStream::connect(address).await.unwrap();
    let body = r#"{"messages":"hello","stream":true}"#;
    let head = "POST /invocations?agent_session_id=session HTTP/1.1\r\nhost: test\r\n";
    let request = format!("{head}content-length: {}\r\n\r\n{body}", body.len());
    caller.write_all(request.as_bytes()).await.unwrap();
    agent.until_open(1).await;
    let mut seen = Vec::new();
    in_time(async {
        while !String::from_utf8_lossy(&seen).contains("partial") {
            assert_ne!(caller.read_buf(&mut seen).await.unwrap(), 0);
        }
    })
    .await;
    stop.stop("the container ends");
    in_time(serving).await.unwrap().unwrap();
    // The session was saved before the process could end.
    assert_eq!(sessions.state("session", "runs"), Some(json!(1)));
    assert_eq!(agent.open_runs(), 0);
}

/// A whole text in the middle of a message compares only with its own part, and a whole message with everything.
#[tokio::test]
async fn a_whole_text_compares_only_with_its_own_run() {
    let update = |contents: Vec<Content>| agent_update(None, contents);
    let whole = |text: &str| Content::text(text).with_merge_mode(MergeMode::Replace);
    let look = || Content::function_call("call-1", "lookup", "{}");
    let mut all = update(vec![
        Content::text("One."),
        look(),
        Content::text("Two. End"),
    ]);
    all.merge_mode = Some(MergeMode::Replace);
    let agent = ActingAgent::new(Act::Stream(vec![
        update(vec![Content::text("One.")]),
        update(vec![look()]),
        update(vec![Content::text("Tw")]),
        update(vec![whole("Two.")]),
        all,
    ]));
    let reply = with_sessions(&agent, &Sessions::default())
        .say("hello", true)
        .await;
    reply.text();
    assert_eq!(reply.deltas(), ["One.", "Tw", "o.", " End"]);
}
