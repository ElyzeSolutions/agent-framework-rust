//! What one person can use up, and what not.

use std::sync::Arc;

use agent_framework_core::types::JsonMap;
use agent_framework_hosting::{AgentState, Owner, RecentSessions, ShelfLimits};
use agent_framework_hosting_openai::conversations::{ConversationsServer, MemoryConversations};
use agent_framework_hosting_openai::responses::{
    ResponsesReply, ResponsesServer, ResponsesSettings,
};
use agent_framework_testkit::{Act, ActingAgent, in_time};
use futures_util::StreamExt as _;
use serde_json::{Value, json};

fn fields(value: Value) -> JsonMap {
    serde_json::from_value(value).unwrap()
}

fn owner(name: &str) -> Owner {
    Owner::new(name).unwrap()
}

fn three() -> ShelfLimits {
    ShelfLimits {
        entries: 3,
        idle: None,
    }
}

/// The id of a new answer in the background, or the status of the error.
async fn begin(server: &ResponsesServer, owner: &Owner) -> Result<String, u16> {
    let body = fields(json!({"input": "Hi", "background": true}));
    let reply = in_time(server.create(owner, &body)).await;
    match reply.map_err(|error| error.status)? {
        ResponsesReply::Accepted(answer) => Ok(answer["id"].as_str().unwrap().to_owned()),
        other => panic!("{other:?}"),
    }
}

async fn ask(server: &ResponsesServer, owner: &Owner) -> String {
    let body = fields(json!({"input": "Hi"}));
    match in_time(server.create(owner, &body)).await.unwrap() {
        ResponsesReply::Done(answer) => answer["id"].as_str().unwrap().to_owned(),
        other => panic!("{other:?}"),
    }
}

/// The answers of the two people are in one shelf. When it drops an answer, its run stops.
#[tokio::test]
async fn many_answers_of_one_person_do_not_stop_the_run_of_another() {
    let agent = ActingAgent::new(Act::Wait(Vec::new())).then(Act::say("ok"));
    let settings = ResponsesSettings {
        answers: three(),
        ..ResponsesSettings::default()
    };
    let server = ResponsesServer::new(AgentState::new(agent.clone())).settings(settings);
    let (ana, ben) = (owner("ana"), owner("ben"));

    let running = begin(&server, &ben).await.unwrap();
    agent.until_open(1).await;
    let finished = ask(&server, &ben).await;
    let mut ids = Vec::new();
    for _ in 0..4 {
        ids.push(ask(&server, &ana).await);
    }
    // Many people, each with one answer.
    for number in 0..5 {
        ask(&server, &owner(&format!("guest {number}"))).await;
    }
    // Ben has more than the others now, but only finished answers go.
    server.get(&ben, &finished).unwrap_err();
    server.get(&ana, &ids[0]).unwrap_err();

    let still = server.get(&ben, &running).unwrap();
    assert_eq!(still["status"], "in_progress");
    assert_eq!(agent.open_runs(), 1);
    let end = in_time(server.cancel(&ben, &running)).await.unwrap();
    assert_eq!(end["status"], "cancelled");
}

#[tokio::test]
async fn one_person_cannot_take_all_places_in_the_background() {
    let agent = ActingAgent::new(Act::Wait(Vec::new()));
    let settings = ResponsesSettings {
        background: 2,
        background_all: 3,
        ..ResponsesSettings::default()
    };
    let server = ResponsesServer::new(AgentState::new(agent)).settings(settings);
    let (ana, ben) = (owner("ana"), owner("ben"));

    let first = begin(&server, &ana).await.unwrap();
    begin(&server, &ana).await.unwrap();
    assert_eq!(begin(&server, &ana).await, Err(429));
    begin(&server, &ben).await.unwrap();
    assert_eq!(begin(&server, &ben).await, Err(429));

    in_time(server.cancel(&ana, &first)).await.unwrap();
    begin(&server, &ben).await.unwrap();
}

#[tokio::test]
async fn many_conversations_of_one_person_keep_the_one_of_another() {
    let talks = ConversationsServer::new(Arc::new(MemoryConversations::new(three())));
    let (ana, ben) = (owner("ana"), owner("ben"));
    let talk = talks.create(&ben, &fields(json!({}))).await.unwrap();
    for _ in 0..4 {
        talks.create(&ana, &fields(json!({}))).await.unwrap();
    }
    talks.get(&ben, talk["id"].as_str().unwrap()).await.unwrap();
}

#[tokio::test]
async fn a_conversation_that_is_too_long_says_so() {
    let sessions = RecentSessions::default().session_bytes(10);
    let state = AgentState::new(ActingAgent::saying("ok")).sessions(Arc::new(sessions));
    let store = Arc::new(MemoryConversations::default());
    let server =
        ResponsesServer::new(state).conversations(Arc::<MemoryConversations>::clone(&store));
    let ana = owner("ana");
    let talks = ConversationsServer::new(store);
    let talk = talks.create(&ana, &fields(json!({}))).await.unwrap();
    let expected = "This conversation is too long for the server. Start a new one.";

    let first = ask(&server, &ana).await;
    let body = fields(json!({"input": "Hi", "previous_response_id": first}));
    let error = server.create(&ana, &body).await.unwrap_err();
    assert_eq!((error.status.as_u16(), &*error.message), (400, expected));
    assert_eq!(error.code.as_deref(), Some("context_length_exceeded"));

    let mut body = fields(json!({"input": "Hi", "conversation": talk["id"]}));
    server.create(&ana, &body).await.unwrap();
    body.insert("background".to_owned(), true.into());
    let ResponsesReply::Accepted(begun) = server.create(&ana, &body).await.unwrap() else {
        panic!("it is no answer in the background");
    };
    let id = begun["id"].as_str().unwrap();
    let mut events = server.read_again(&ana, id, None).unwrap();
    while in_time(events.next()).await.is_some() {}
    let end = server.get(&ana, id).unwrap();
    assert_eq!(end["status"], "failed");
    assert_eq!(end["error"]["message"], expected);
}
