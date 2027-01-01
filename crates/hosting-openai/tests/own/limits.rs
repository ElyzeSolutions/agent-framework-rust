//! What one person can use up, and what not.

use std::sync::Arc;

use agent_framework_core::types::JsonMap;
use agent_framework_hosting::{AgentState, Owner, RecentSessions, ShelfLimits};
use agent_framework_hosting_openai::Page;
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

/// An answer to an input of this length.
async fn ask_long(server: &ResponsesServer, owner: &Owner, length: usize) -> String {
    let body = fields(json!({"input": "x".repeat(length)}));
    match in_time(server.create(owner, &body)).await.unwrap() {
        ResponsesReply::Done(answer) => answer["id"].as_str().unwrap().to_owned(),
        other => panic!("{other:?}"),
    }
}

fn with_bytes(agent: &ActingAgent, answers_bytes: usize) -> ResponsesServer {
    let settings = ResponsesSettings {
        answers_bytes,
        ..ResponsesSettings::default()
    };
    ResponsesServer::new(AgentState::new(agent.clone())).settings(settings)
}

#[tokio::test]
async fn the_answers_have_a_limit_in_bytes() {
    let server = with_bytes(&ActingAgent::saying("ok"), 100_000);
    let (ana, ben) = (owner("ana"), owner("ben"));
    let of_ben = ask_long(&server, &ben, 10).await;
    let mut ids = Vec::new();
    for _ in 0..3 {
        ids.push(ask_long(&server, &ana, 40_000).await);
    }
    server.get(&ana, &ids[0]).unwrap_err();
    server.get(&ana, &ids[1]).unwrap();
    server.get(&ben, &of_ben).unwrap();

    // One that is too large alone reaches its caller, and pushes nobody out.
    let large = ask_long(&server, &ana, 200_000).await;
    assert_eq!(server.get(&ana, &large).unwrap_err().status, 404);
    server.get(&ana, &ids[2]).unwrap();
    // The session is there, so the conversation goes on.
    let body = fields(json!({"input": "Hi", "previous_response_id": large}));
    in_time(server.create(&ana, &body)).await.unwrap();
}

#[tokio::test]
async fn an_answer_in_the_background_counts_with_its_size_at_the_end() {
    let long = "y".repeat(60_000);
    let server = with_bytes(&ActingAgent::saying(&long), 300_000);
    let ana = owner("ana");
    let body = fields(json!({"input": "x".repeat(400_000), "background": true}));
    let error = in_time(server.create(&ana, &body)).await.unwrap_err();
    assert_eq!(
        (error.status.as_u16(), &*error.message),
        (
            400,
            "The input is too large for an answer in the background."
        )
    );

    let mut ids = Vec::new();
    for _ in 0..3 {
        let id = begin(&server, &ana).await.unwrap();
        let mut events = server.read_again(&ana, &id, None).unwrap();
        while in_time(events.next()).await.is_some() {}
        // The task measures the answer right after its last event.
        tokio::task::yield_now().await;
        ids.push(id);
    }
    server.get(&ana, &ids[0]).unwrap_err();
    assert_eq!(server.get(&ana, &ids[2]).unwrap()["status"], "completed");
}

#[tokio::test]
async fn the_conversations_have_a_limit_in_bytes() {
    let store = MemoryConversations::default()
        .conversation_bytes(60_000)
        .total_bytes(100_000);
    let store = Arc::new(store);
    let talks = ConversationsServer::new(Arc::<MemoryConversations>::clone(&store));
    let (ana, ben) = (owner("ana"), owner("ben"));
    let item = |length: usize| {
        let item = json!({"role": "user", "content": "x".repeat(length)});
        fields(json!({"items": [item]}))
    };
    let of_ben = talks.create(&ben, &item(10)).await.unwrap();
    let mut ids = Vec::new();
    for _ in 0..3 {
        // The items come later, so the size changes while the conversation is here.
        let talk = talks.create(&ana, &fields(json!({}))).await.unwrap();
        let id = talk["id"].as_str().unwrap().to_owned();
        talks.add_items(&ana, &id, &item(40_000)).await.unwrap();
        ids.push(id);
    }
    talks.get(&ana, &ids[0]).await.unwrap_err();
    talks.get(&ana, &ids[1]).await.unwrap();
    let of_ben = of_ben["id"].as_str().unwrap();
    talks.get(&ben, of_ben).await.unwrap();

    let error = talks.add_items(&ana, &ids[2], &item(40_000)).await;
    let error = error.unwrap_err();
    assert_eq!(error.code.as_deref(), Some("context_length_exceeded"));
    let items = talks.items(&ana, &ids[2], &Page::default()).await.unwrap();
    let first = items["data"][0]["id"].as_str().unwrap();
    // An item that goes makes room again.
    talks.delete_item(&ana, &ids[2], first).await.unwrap();
    let again = talks.add_items(&ana, &ids[2], &item(40_000)).await;
    again.unwrap();
}

/// The same as for a session: the answer that makes it too large still arrives.
#[tokio::test]
async fn a_conversation_without_place_ends_after_the_answer() {
    let store = Arc::new(MemoryConversations::default().conversation_bytes(1_000));
    let state = AgentState::new(ActingAgent::saying("ok"));
    let server =
        ResponsesServer::new(state).conversations(Arc::<MemoryConversations>::clone(&store));
    let talks = ConversationsServer::new(store);
    let ana = owner("ana");
    let talk = talks.create(&ana, &fields(json!({}))).await.unwrap();
    let body = fields(json!({"input": "x".repeat(2_000), "conversation": talk["id"]}));
    let reply = in_time(server.create(&ana, &body)).await.unwrap();
    assert!(matches!(reply, ResponsesReply::Done(_)));

    let body = fields(json!({"input": "Hi", "conversation": talk["id"]}));
    let error = in_time(server.create(&ana, &body)).await.unwrap_err();
    assert_eq!(error.code.as_deref(), Some("context_length_exceeded"));
}
