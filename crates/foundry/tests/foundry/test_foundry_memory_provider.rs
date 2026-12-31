use agent_framework_core::types::{Content, Message, Role};
use agent_framework_core::{ContextProvider as _, Environment, Session};
use agent_framework_foundry::{FoundryMemory, FoundryMemoryBuilder, FoundryProject};
use serde_json::{Value, json};

use crate::foundry::{ENDPOINT, Tokens, own};
use crate::memories::{Store, added, after, before, found, state};
use crate::requests::{Service, run};

fn unsaid() -> FoundryMemoryBuilder {
    let builder = FoundryMemory::builder().environment(Environment::empty());
    builder.store("test_store").scope("user_123")
}

fn error_of(builder: FoundryMemoryBuilder) -> String {
    builder.build().unwrap_err().message().to_owned()
}

fn user(text: &str) -> Vec<Message> {
    vec![Message::user(text)]
}

fn assistant(text: &str) -> Vec<Message> {
    vec![Message::assistant(text)]
}

fn contents(body: &Value) -> Vec<&str> {
    let items = body["items"].as_array().unwrap();
    items
        .iter()
        .map(|item| item["content"].as_str().unwrap())
        .collect()
}

#[test]
fn test_init_with_all_params() {
    let builder = Store::default().builder().id("custom_source");
    let builder = builder.prompt("Custom prompt").update_delay(60);
    let memory = builder.build().unwrap();
    assert_eq!(memory.id(), "custom_source");
    assert_eq!(memory.store_name(), "test_store");
    assert_eq!(memory.scope(&Session::new()).unwrap(), "user_123");
    assert_eq!(memory.prompt(), "Custom prompt");
    assert_eq!(memory.update_delay(), 60);
}

#[test]
fn test_init_default_source_id() {
    let memory = Store::default().memory();
    assert_eq!(memory.id(), FoundryMemory::DEFAULT_ID);
    assert_eq!(memory.id(), "foundry_memory");
}

#[test]
fn test_init_default_context_prompt() {
    let prompt = "## Memories\nConsider the following memories when answering user questions:";
    assert_eq!(Store::default().memory().prompt(), prompt);
}

#[test]
fn test_init_default_update_delay() {
    assert_eq!(Store::default().memory().update_delay(), 300);
}

#[test]
fn test_init_with_project_endpoint_and_credential() {
    let builder = unsaid().project_endpoint(ENDPOINT);
    builder.credential(Tokens::default()).build().unwrap();
    // The same project with a connection of the test, to see what it sends.
    let service = Service::new();
    let project = own(&service).build().unwrap();
    let memory = unsaid().project(project).build().unwrap();
    before(&memory, &Session::new(), Vec::new());
    let headers = service.request().headers;
    assert_eq!(headers["authorization"], "Bearer secret-1");
    let agent = headers["user-agent"].to_str().unwrap();
    assert!(agent.starts_with("agent-framework-rust/"), "{agent}");
    assert!(agent.contains("(feat="), "{agent}");
}

#[test]
fn test_init_requires_project_endpoint_without_project_client() {
    let error = error_of(unsaid());
    assert!(error.contains("project endpoint is required"), "{error}");
}

#[test]
fn test_init_requires_credential_without_project_client() {
    let error = error_of(unsaid().project_endpoint(ENDPOINT));
    assert!(error.contains("Azure credential is required"), "{error}");
}

#[test]
fn test_init_requires_memory_store_name() {
    let error = error_of(Store::default().builder().store(""));
    assert!(error.contains("memory_store_name is required"), "{error}");
}

#[test]
fn test_init_requires_scope() {
    let error = error_of(Store::default().builder().scope(""));
    assert!(error.contains("scope is required"), "{error}");
    let project = FoundryProject::from_transport(Store::default());
    let builder = FoundryMemory::builder().project(project);
    let error = error_of(builder.store("test_store"));
    assert!(error.contains("scope is required"), "{error}");
}

#[test]
fn test_retrieves_static_memories_on_first_run() {
    let texts = ["User prefers Python", "User is based in Seattle"];
    let store = Store::new([found("s1", &texts), found("s2", &texts)]);
    let session = Session::with_id("test-session");
    before(&store.memory(), &session, user("Hello"));
    let [general, fitting] = <[_; 2]>::try_from(store.bodies("search_memories")).unwrap();
    assert_eq!(general, json!({"scope": "user_123"}));
    assert_eq!(contents(&fitting), ["Hello"]);
    let state = state(&session);
    let known = texts.map(|text| json!({"content": text}));
    assert_eq!(state["static_memories"], json!(known));
    assert_eq!(state["initialized"], true);
}

#[test]
fn test_contextual_memories_added_to_context() {
    let store = Store::new([
        found("search-1", &["User prefers Python"]),
        found("search-123", &["Last discussed async patterns"]),
    ]);
    let memory = store.memory();
    let session = Session::with_id("test-session");
    let turn = before(&memory, &session, user("Hello"));
    let [(id, messages)] = turn.context() else {
        panic!("the memory adds one list");
    };
    assert_eq!(&**id, memory.id());
    assert_eq!(messages.len(), 1);
    let [text] = <[_; 1]>::try_from(added(&turn)).unwrap();
    assert!(text.contains("User prefers Python"), "{text}");
    assert!(text.contains("Last discussed async patterns"), "{text}");
    assert!(text.contains(memory.prompt()), "{text}");
    assert_eq!(state(&session)["previous_search_id"], "search-123");
}

#[test]
fn test_empty_input_skips_contextual_search() {
    let store = Store::new([found("s1", &[])]);
    let turn = before(&store.memory(), &Session::new(), user(""));
    assert_eq!(store.requests().len(), 1);
    assert_eq!(added(&turn), Vec::<String>::new());
}

#[test]
fn test_empty_search_results_no_messages() {
    let store = Store::new([found("s1", &[]), found("s2", &[])]);
    let session = Session::new();
    let turn = before(&store.memory(), &session, user("test"));
    assert_eq!(added(&turn), Vec::<String>::new());
    assert_eq!(state(&session).get("previous_search_id"), None);
}

#[test]
fn test_static_memories_only_retrieved_once() {
    let store = Store::new([found("s1", &["Static memory"]), found("s2", &[])]);
    let memory = store.memory();
    let session = Session::with_id("test-session");
    before(&memory, &session, user("Hello"));
    assert_eq!(store.requests().len(), 2);
    let turn = before(&memory, &session, user("World"));
    let bodies = store.bodies("search_memories");
    assert_eq!(bodies.len(), 3);
    assert_eq!(contents(&bodies[2]), ["World"]);
    // The model still gets it.
    assert!(added(&turn)[0].ends_with("\nStatic memory"));
}

#[test]
fn test_handles_search_exception_gracefully() {
    let store = Store::broken();
    let session = Session::new();
    let turn = before(&store.memory(), &session, user("Hello"));
    assert_eq!(added(&turn), Vec::<String>::new());
    assert_eq!(store.requests().len(), 2);
    assert_eq!(state(&session)["initialized"], true);
}

#[test]
fn test_stores_input_and_response() {
    let store = Store::new([json!({"update_id": "update-456"})]);
    let session = Session::new();
    after(
        &store.memory(),
        &session,
        user("question"),
        assistant("answer"),
    );
    let [body] = <[_; 1]>::try_from(store.bodies("update_memories")).unwrap();
    assert_eq!(body["scope"], "user_123");
    let items = json!([
        {"type": "message", "role": "user", "content": "question"},
        {"type": "message", "role": "assistant", "content": "answer"},
    ]);
    assert_eq!(body["items"], items);
    assert_eq!(state(&session)["previous_update_id"], "update-456");
}

#[test]
fn test_only_stores_user_assistant_system() {
    let store = Store::default();
    let mut input = user("hello");
    input.push(Message::new(Role::TOOL, vec![Content::text("tool output")]));
    input.push(Message::system("be kind"));
    after(&store.memory(), &Session::new(), input, assistant("reply"));
    let [body] = <[_; 1]>::try_from(store.bodies("update_memories")).unwrap();
    assert_eq!(contents(&body), ["hello", "reply"]);
}

#[test]
fn test_skips_empty_messages() {
    let store = Store::default();
    let input = vec![Message::user(""), Message::user("   ")];
    after(&store.memory(), &Session::new(), input, Vec::new());
    assert_eq!(store.requests().len(), 0);
}

#[test]
fn test_uses_configured_update_delay() {
    let store = Store::default();
    let memory = store.builder().update_delay(60).build().unwrap();
    after(&memory, &Session::new(), user("hi"), assistant("hey"));
    assert_eq!(store.bodies("update_memories")[0]["update_delay"], 60);
}

#[test]
fn test_uses_previous_update_id_for_incremental_updates() {
    let answers = ["update-1", "update-2"].map(|id| json!({"update_id": id}));
    let store = Store::new(answers);
    let memory = store.memory();
    let session = Session::new();
    after(&memory, &session, user("first"), assistant("response1"));
    assert_eq!(state(&session)["previous_update_id"], "update-1");
    after(&memory, &session, user("second"), assistant("response2"));
    let [first, second] = <[_; 2]>::try_from(store.bodies("update_memories")).unwrap();
    assert_eq!(first.get("previous_update_id"), None);
    assert_eq!(second["previous_update_id"], "update-1");
    assert_eq!(state(&session)["previous_update_id"], "update-2");
}

#[test]
fn test_handles_update_exception_gracefully() {
    let store = Store::broken();
    let session = Session::new();
    after(&store.memory(), &session, user("hi"), assistant("hey"));
    assert_eq!(store.requests().len(), 1);
    assert_eq!(state(&session).get("previous_update_id"), None);
    // The next run can try it again.
    run(store
        .memory()
        .wait_for_updates(&session, std::time::Duration::ZERO))
    .unwrap();
}
