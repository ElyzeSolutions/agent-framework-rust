//! Memories: whose they are, and what happens when something goes wrong.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::Message;
use agent_framework_core::{AgentExt as _, ContextProvider as _, Session, Turn};
use agent_framework_foundry::{FoundryMemory, FoundryProject};
use agent_framework_testkit::{FakeClient, Logs, say};
use agent_framework_transport::{
    BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use http::StatusCode;
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::memories::{Store, added, after, before, found, state};
use crate::requests::run;

fn hello() -> Vec<Message> {
    vec![Message::user("Hello")]
}

#[test]
fn an_agent_gives_the_memories_to_its_model_and_learns_from_the_answer() {
    let store = Store::new([
        found("s1", &["Likes tea."]),
        found("s2", &["Lives in Bern."]),
    ]);
    let client = FakeClient::new([say("Hi!")]);
    let agent = ChatAgent::builder(client.clone()).provider(store.memory());
    let agent = agent.build().unwrap();
    run(async { agent.run("Hello").session(&Session::new()).await }).unwrap();
    let requests = client.requests();
    let texts: Vec<_> = requests[0]
        .messages
        .entries()
        .iter()
        .map(|it| it.message.text())
        .collect();
    let [memories, question] = <[_; 2]>::try_from(texts).unwrap();
    assert!(
        memories.ends_with("\nLikes tea.\nLives in Bern."),
        "{memories}"
    );
    assert_eq!(question, "Hello");
    let items = &store.bodies("update_memories")[0]["items"];
    assert_eq!(items[0]["content"], "Hello");
    assert_eq!(items[1]["content"], "Hi!");
    // The memories came from the store, so it does not learn them again.
    assert_eq!(items.as_array().unwrap().len(), 2);
}

#[test]
fn the_scope_can_come_from_the_session_and_nothing_of_one_person_goes_to_another() {
    let store = Store::new([
        found("a1", &["Anna likes tea."]),
        found("a2", &["Anna asked about Bern."]),
        json!({"update_id": "update-a"}),
        found("b1", &["Ben likes coffee."]),
    ]);
    let memory = store.builder().scope_of(|session| {
        let user = session.get::<String>("user").ok().flatten();
        user.unwrap_or_default()
    });
    let memory = memory.build().unwrap();
    let session = Session::new();
    session.set("user", "anna".to_owned());
    before(&memory, &session, hello());
    after(&memory, &session, hello(), Vec::new());
    session.set("user", "ben".to_owned());
    let turn = before(&memory, &session, hello());
    let texts = added(&turn);
    assert!(texts[0].ends_with(":\nBen likes coffee."), "{texts:?}");
    let bodies = store.bodies("search_memories");
    assert_eq!(bodies.len(), 4);
    for body in &bodies[2..] {
        assert_eq!(body["scope"], "ben");
        assert_eq!(body.get("previous_search_id"), None);
    }
    after(&memory, &session, hello(), Vec::new());
    let update = &store.bodies("update_memories")[1];
    assert_eq!(update["scope"], "ben");
    assert_eq!(update.get("previous_update_id"), None);
}

/// A store that holds its first answer until the test lets it go.
struct Held {
    store: Store,
    is_first: AtomicBool,
    gate: Arc<Notify>,
}

impl Transport for Held {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        let answer = self.store.send(request);
        let is_held = self.is_first.swap(false, Ordering::SeqCst);
        Box::pin(async move {
            if is_held {
                self.gate.notified().await;
            }
            answer.await
        })
    }
}

#[test]
fn a_slow_answer_for_one_person_does_not_go_into_the_state_of_another() {
    let gate = Arc::new(Notify::new());
    let held = Held {
        store: Store::new([
            found("a1", &["Anna likes tea."]),
            found("b1", &["Ben likes coffee."]),
        ]),
        is_first: AtomicBool::new(true),
        gate: Arc::clone(&gate),
    };
    let project = FoundryProject::from_transport(held);
    let memory = Store::default().builder().project(project);
    let memory = memory.scope_of(|session| session.get::<String>("user").unwrap().unwrap());
    let memory = memory.build().unwrap();
    let session = Session::new();
    session.set("user", "anna".to_owned());
    let turn = || {
        let mut turn = Turn::default();
        turn.session = session.clone();
        turn.input = hello();
        turn
    };
    let (mut anna, mut ben) = (turn(), turn());
    run(async {
        let second = async {
            session.set("user", "ben".to_owned());
            memory.before_run(&mut ben).await.unwrap();
            gate.notify_one();
        };
        let (first, ()) = tokio::join!(memory.before_run(&mut anna), second);
        first.unwrap();
    });
    assert!(added(&anna)[0].ends_with("Anna likes tea."));
    assert!(added(&ben)[0].ends_with("Ben likes coffee."));
    let state = state(&session);
    assert_eq!(state["scope"], "ben");
    let known = json!([{"content": "Ben likes coffee."}]);
    assert_eq!(state["static_memories"], known);
}

#[test]
fn a_session_without_a_scope_sends_nothing() {
    let store = Store::default();
    let memory = store
        .builder()
        .scope_of(|_| " ".to_owned())
        .build()
        .unwrap();
    let logs = Logs::start();
    let session = Session::new();
    assert_eq!(
        added(&before(&memory, &session, hello())),
        Vec::<String>::new()
    );
    after(&memory, &session, hello(), Vec::new());
    assert_eq!(logs.warnings().len(), 2);
    run(memory.delete_memories(&session)).unwrap_err();
    assert_eq!(store.requests().len(), 0);
}

#[test]
fn a_failed_search_keeps_the_general_memories() {
    let error = json!({"error": {"message": "busy"}});
    let store = Store::with([
        (StatusCode::OK, found("s1", &["Likes tea."])),
        (StatusCode::TOO_MANY_REQUESTS, error),
    ]);
    let turn = before(&store.memory(), &Session::new(), hello());
    assert!(added(&turn)[0].ends_with("\nLikes tea."));
}

#[test]
fn a_strange_answer_or_a_strange_state_does_not_stop_a_run() {
    for answer in [
        json!([]),
        json!("text"),
        json!({"memories": "none", "search_id": 5}),
        json!({"memories": [null, {}, {"memory_item": {"content": 7}}]}),
    ] {
        let store = Store::new([answer.clone(), answer.clone(), answer]);
        let session = Session::new();
        let memory = store.memory();
        assert_eq!(
            added(&before(&memory, &session, hello())),
            Vec::<String>::new()
        );
        after(&memory, &session, hello(), Vec::new());
        assert_eq!(state(&session).get("previous_update_id"), None);
    }
    let session = Session::new();
    session.set("foundry_memory", json!({"initialized": "perhaps"}));
    let turn = before(&Store::default().memory(), &session, hello());
    assert_eq!(added(&turn), Vec::<String>::new());
}

#[test]
fn the_state_keeps_what_another_version_wrote() {
    let store = Store::new([found("s1", &["Likes tea."])]);
    let session = Session::new();
    let known = json!({
        "initialized": true,
        "static_memories": [{"content": "Likes tea.", "kind": "chat"}],
        "new_field": 1,
    });
    session.set("foundry_memory", known);
    before(&store.memory(), &session, hello());
    assert_eq!(store.requests().len(), 1);
    assert_eq!(state(&session)["new_field"], 1);
}

#[test]
fn a_program_chooses_what_is_searched_and_stored_and_how_much_comes_back() {
    let store = Store::new([found("s1", &[]), found("s2", &[])]);
    let is_open = |message: &Message| !message.text().contains("secret");
    let builder = store.builder().search_only(is_open).store_only(is_open);
    let memory = builder.max_memories(5).build().unwrap();
    let input = vec![Message::user("a secret"), Message::user("Hello")];
    let session = Session::new();
    before(&memory, &session, input.clone());
    after(
        &memory,
        &session,
        input,
        vec![Message::assistant("no secret")],
    );
    let searches = store.bodies("search_memories");
    for search in &searches {
        assert_eq!(search["options"], json!({"max_memories": 5}));
    }
    let item = json!([{"type": "message", "role": "user", "content": "Hello"}]);
    assert_eq!(searches[1]["items"], item);
    assert_eq!(store.bodies("update_memories")[0]["items"], item);
}

#[test]
fn two_programs_can_make_the_same_store() {
    let error = |status| (status, json!({"error": {"message": "x"}}));
    let answers = [error(StatusCode::NOT_FOUND), error(StatusCode::CONFLICT)];
    let store = Store::with(answers);
    assert!(!run(store.memory().ensure_store("chat", "embedding", None)).unwrap());
    let body: Value = serde_json::from_slice(&store.requests()[1].body).unwrap();
    assert_eq!(body.get("description"), None);
    let broken = Store::broken().memory();
    run(broken.ensure_store("chat", "embedding", None)).unwrap_err();
}

#[test]
fn review_delete_preserves_the_new_scope() {
    let gate = Arc::new(Notify::new());
    let held = Held {
        store: Store::new([json!({}), found("b1", &["Likes coffee."]), found("b2", &[])]),
        is_first: AtomicBool::new(true),
        gate: Arc::clone(&gate),
    };
    let memory = Store::default()
        .builder()
        .project(FoundryProject::from_transport(held))
        .scope_of(|session| session.get::<String>("user").unwrap().unwrap())
        .build()
        .unwrap();
    let session = Session::new();
    session.set("user", "anna".to_owned());
    let mut turn = Turn::default();
    turn.session = session.clone();
    turn.input = hello();
    run(async {
        let switch = async {
            session.set("user", "ben".to_owned());
            memory.before_run(&mut turn).await.unwrap();
            assert_eq!(state(&session)["scope"], "ben");
            gate.notify_one();
        };
        let (deleted, ()) = tokio::join!(biased; memory.delete_memories(&session), switch);
        deleted.unwrap();
    });
    assert_eq!(state(&session)["scope"], "ben");
}

/// The store holds the first answer. This is a memory for one person with it.
fn held(answers: impl IntoIterator<Item = Value>) -> (Arc<Notify>, FoundryMemory) {
    let gate = Arc::new(Notify::new());
    let held = Held {
        store: Store::new(answers),
        is_first: AtomicBool::new(true),
        gate: Arc::clone(&gate),
    };
    let project = FoundryProject::from_transport(held);
    let memory = Store::default().builder().project(project);
    (gate, memory.scope("anna").build().unwrap())
}

fn turn_of(session: &Session, input: Vec<Message>) -> Turn {
    let mut turn = Turn::default();
    turn.session = session.clone();
    turn.input = input;
    turn
}

#[test]
fn a_late_search_does_not_bring_deleted_memories_back() {
    // The first search ends after the deletion and after the next run, which starts a new record for the same person.
    let (gate, memory) = held([found("old", &["Likes tea."]), json!({}), found("new", &[])]);
    let session = Session::new();
    let mut late = turn_of(&session, Vec::new());
    let mut next = turn_of(&session, Vec::new());
    run(async {
        let others = async {
            memory.delete_memories(&session).await.unwrap();
            assert_eq!(state(&session), Value::Null);
            memory.before_run(&mut next).await.unwrap();
            gate.notify_one();
        };
        let (first, ()) = tokio::join!(biased; memory.before_run(&mut late), others);
        first.unwrap();
    });
    let state = state(&session);
    assert_eq!(state["scope"], "anna");
    assert_eq!(state["static_memories"], json!([]));
}

#[test]
fn a_late_search_after_a_deletion_leaves_no_record() {
    let (gate, memory) = held([found("old", &["Likes tea."]), json!({})]);
    let session = Session::new();
    let mut late = turn_of(&session, Vec::new());
    run(async {
        let delete = async {
            memory.delete_memories(&session).await.unwrap();
            gate.notify_one();
        };
        let (first, ()) = tokio::join!(biased; memory.before_run(&mut late), delete);
        first.unwrap();
    });
    assert_eq!(state(&session), Value::Null);
}

#[test]
fn a_deletion_that_nobody_waits_for_leaves_no_memory_in_the_session() {
    let store = Store::new([found("s1", &["Likes tea."])]);
    let session = Session::new();
    let memory = store.builder().scope("anna").build().unwrap();
    before(&memory, &session, Vec::new());
    assert!(state(&session).to_string().contains("tea"));
    let (_gate, held) = held([json!({})]);
    run(async {
        let work = held.delete_memories(&session);
        let short = std::time::Duration::from_millis(5);
        tokio::time::timeout(short, work).await.unwrap_err();
    });
    assert!(!state(&session).to_string().contains("tea"));
}

#[test]
fn a_state_that_nobody_can_read_does_not_stop_a_deletion() {
    let store = Store::new([json!({})]);
    let session = Session::new();
    session.set(FoundryMemory::DEFAULT_ID, json!("Likes tea."));
    run(store.memory().delete_memories(&session)).unwrap();
    assert_eq!(store.bodies("delete_scope").len(), 1);
    assert_eq!(state(&session), Value::Null);
}
