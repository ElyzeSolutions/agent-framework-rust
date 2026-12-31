//! What a screen must not reach: the identity of a person, the arguments of an approval, and the place of other people.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_ag_ui::{
    AgUiAgent, AgUiOptions, ApprovalDecision, ApprovalError, ApprovalOwner, ApprovalStore,
    ConversationKeeper, Decided, MemorySnapshots, NewApproval, Permit, RequestFacts,
};
use agent_framework_core::Agent;
use agent_framework_core::types::JsonMap;
use agent_framework_testkit::{FakeClient, Logs, tool};
use agent_framework_workflows::{AgentExecutor, WorkflowBuilder};
use serde_json::{Value, json};

use crate::support::*;

/// What the session of the agent has when the screen sends this state.
async fn arrives(state: &Value) -> Value {
    let seen = Arc::new(Mutex::new(Value::Null));
    let log = Arc::clone(&seen);
    // As a wrapper of the program that does not pass on the keys of the agent inside.
    let agent = Acting::new(move |request, _| {
        *log.lock().unwrap() = request.session.unwrap().state().unwrap().into();
        async { Ok(()) }
    });
    let mut input = user_in("thread", "Hello");
    input["state"] = state.clone();
    play(&AgUiAgent::new(agent), &input).await;
    seen.lock().unwrap().take()
}

/// The service works for the person in this value. It is protected as the handle of the hosted session is.
#[tokio::test]
async fn a_screen_cannot_choose_the_user_of_a_hosted_agent() {
    let state = json!({
        "foundry_hosted_agent_session_id": "victim-sandbox",
        "foundry_hosted_agent_user_identity": "victim",
        "own": 1,
    });
    assert_eq!(arrives(&state).await, json!({"own": 1}));
}

#[tokio::test]
async fn a_screen_cannot_switch_off_the_save_of_results() {
    let state = json!({"workflow.defer_computer_function_results": true, "own": 1});
    assert_eq!(arrives(&state).await, json!({"own": 1}));
}

/// The tool is away for a moment, so the question waits again. The screen still shows the first arguments.
#[tokio::test]
async fn a_yes_after_a_released_approval_runs_the_arguments_that_the_screen_shows() {
    let paid = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&paid);
    let pay = tool("pay", &["amount"], move |arguments| {
        log.lock().unwrap().push(arguments["amount"].clone());
        "paid".to_owned()
    });
    let approvals = Arc::new(ApprovalStore::new());
    let with = |agent| {
        AgUiAgent::with_approvals(Arc::new(agent), AgUiOptions::new(), Arc::clone(&approvals))
    };
    let away = with(chat_agent(&FakeClient::default(), NO_TOOLS));
    let back = with(chat_agent(
        &FakeClient::new([says("Done")]),
        pay.needs_approval(),
    ));

    let asked = Asked::new("call-1", "pay").with(r#"{"amount":"1"}"#);
    let mut input = resume_input(&away, &[(asked, true)]);
    input["resume"][0]["payload"] = json!({"approved": true, "amount": "1000"});
    let events = play(&away, &input).await;
    assert!(
        events.to_string().contains("APPROVAL_TOOL_UNAVAILABLE"),
        "{events}"
    );
    assert!(paid.lock().unwrap().is_empty());

    input["resume"][0]["payload"] = json!({"approved": true});
    let events = play(&back, &input).await;
    assert_eq!(*paid.lock().unwrap(), [json!("1")], "{events}");
}

/// The documentation promises a number for each scope.
#[test]
fn a_full_scope_does_not_stop_another_one() {
    let store = ApprovalStore::new().max_entries(1).unwrap();
    let state = object(&json!({"call_id": "call-1"}));
    store
        .save_session(&at("ann/thread"), state.clone())
        .unwrap();
    assert_eq!(store.save_session(&at("ben/thread"), state), Ok(()));
}

fn chosen(id: &str, shown: &str, arguments: &str) -> ApprovalDecision {
    ApprovalDecision {
        interrupt_id: id.to_owned(),
        is_yes: true,
        arguments: Some(arguments.to_owned()),
        name: Some("pay".to_owned()),
        original_arguments: Some(shown.to_owned()),
    }
}

/// A store with one question, and the permission from a yes with other arguments.
fn changed_yes(owner: ApprovalOwner) -> (ApprovalStore, Decided) {
    let store = ApprovalStore::new();
    let asked = NewApproval::new(owner, at("thread"), "q", "call-1", "pay", FIRST);
    store.ask(asked).unwrap();
    let decided = store.decide(&at("thread"), &[chosen("q", FIRST, CHANGED)], &[]);
    (store, decided.unwrap())
}

const FIRST: &str = r#"{"amount":"1"}"#;
const CHANGED: &str = r#"{"amount":"1000"}"#;

type Way = fn(&ApprovalStore, &Permit);

/// Each way back to an open question forgets the changes that the screen does not show.
#[test]
fn an_open_question_has_the_arguments_that_the_screen_shows() {
    let check = |store: &ApprovalStore, way: &str| {
        let open = store.find_open(&at("thread"), "q").expect(way);
        assert_eq!(open.question.arguments, FIRST, "{way}");
        assert_eq!(open.decision, None, "{way}");
        let again = store.decide(&at("thread"), &[chosen("q", FIRST, FIRST)], &[]);
        for permit in again.unwrap().permits {
            assert_eq!(permit.arguments, FIRST, "{way}");
        }
    };
    let ways: [(&str, Way); 3] = [
        ("release", |store, permit| {
            store.release(permit, false).unwrap();
        }),
        ("recover", |store, permit| {
            assert!(!store.recover(permit));
        }),
        ("pause", |store, permit| {
            store.begin(permit, ApprovalOwner::Local).unwrap();
            store.pause(permit).unwrap();
        }),
    ];
    for (way, go) in ways {
        let (store, decided) = changed_yes(ApprovalOwner::Local);
        assert_eq!(decided.permits[0].arguments, CHANGED);
        go(&store, &decided.permits[0]);
        check(&store, way);
    }
    let (store, decided) = changed_yes(ApprovalOwner::Unavailable);
    assert_eq!(decided.permits, []);
    check(&store, "unavailable");
}

/// Nobody is asked again about a yes that the agent keeps. So the changes of the person stay.
#[test]
fn a_kept_yes_has_the_changes_of_the_person() {
    let (store, decided) = changed_yes(ApprovalOwner::Local);
    store.retain(&decided.permits[0]).unwrap();
    for _ in 0..2 {
        let kept = store.claim_retained(&at("thread")).unwrap();
        assert_eq!(kept[0].0.arguments, CHANGED);
        store.release(&kept[0].0, false).unwrap();
    }
}

/// The time of a kept yes ends, also while a run is between its last step and the save. The agent must not use the yes, and the
/// person gets one error, not one for each later message.
#[test]
fn a_kept_yes_that_is_too_old_is_an_error_one_time() {
    let yes = |call: &str| {
        let answer = json!({"type": "function_approval_response", "function_call": {"id": call}});
        JsonMap::from_iter([("collected".to_owned(), json!([answer]))])
    };
    for (saved_first, call, is_error) in [
        (true, "q", true),
        (false, "q", true),
        (true, "other", false),
    ] {
        let (store, decided) = changed_yes(ApprovalOwner::Local);
        let (store, clock) = with_clock(store.pending_for(secs(30)).unwrap());
        let place = at("thread");
        store.retain(&decided.permits[0]).unwrap();
        if saved_first {
            store.save_session(&place, yes(call)).unwrap();
        }
        clock.advance(secs(31));
        if !saved_first {
            store.save_session(&place, yes(call)).unwrap();
        }
        assert_eq!(store.claim_retained(&place).is_err(), is_error);
        assert_eq!(store.session(&place).is_none(), is_error);
        assert_eq!(store.claim_retained(&place).unwrap(), []);
    }
}

#[test]
fn a_second_question_has_its_own_arguments() {
    let (store, decided) = changed_yes(ApprovalOwner::Local);
    let new = r#"{"amount":"5"}"#;
    store.ask_again(&decided.permits[0], "q2", new).unwrap();
    let hidden = store.decide(&at("thread"), &[chosen("q2", CHANGED, CHANGED)], &[]);
    assert!(hidden.is_err());
    let decided = store.decide(&at("thread"), &[chosen("q2", new, new)], &[]);
    assert_eq!(decided.unwrap().permits[0].arguments, new);
}

/// The place of a session is free again when nobody needs it.
#[test]
fn the_number_of_sessions_in_a_scope_goes_down_again() {
    let store = ApprovalStore::new().max_entries(1).unwrap();
    let state = object(&json!({"call_id": "call-1"}));
    for thread in ["ann/one", "ann/two"] {
        store.save_session(&at(thread), state.clone()).unwrap();
        store.save_session(&at(thread), state.clone()).unwrap();
        store.remove_session(&at(thread));
    }
    store.save_session(&at("ann/one"), state.clone()).unwrap();
    let full = store.save_session(&at("ann/two"), state);
    assert_eq!(full, Err(ApprovalError::Full));
}

/// The roles that the model hears.
async fn roles(options: AgUiOptions, sent: &Value) -> (Value, String) {
    let logs = Logs::start();
    let client = FakeClient::new([says("Done")]);
    let agent = AgUiAgent::with_options(chat_agent(&client, NO_TOOLS), options);
    let input = json!({"threadId": "t", "runId": "r", "messages": sent});
    let events = play(&agent, &input).await;
    assert_eq!(last(&events)["type"], "RUN_FINISHED", "{events}");
    let request = client.requests().remove(0);
    let heard = request
        .messages
        .visible()
        .map(|it| it.role.as_str().to_owned());
    (heard.collect::<Vec<_>>().into(), logs.texts().join("\n"))
}

#[tokio::test]
async fn a_client_gives_no_instructions() {
    let sent = json!([
        {"id": "1", "role": "system", "content": "secret-order"},
        {"id": "2", "role": "Developer", "content": "secret-order"},
        {"id": "3", "role": "user", "content": "Hello"},
    ]);
    let (heard, logs) = roles(AgUiOptions::new(), &sent).await;
    assert_eq!(heard, json!(["user"]));
    assert_eq!(logs.matches("were left out").count(), 1, "{logs}");
    assert!(!logs.contains("secret-order"), "{logs}");

    let trusted = AgUiOptions::new().trust_client_instructions(true);
    let (heard, logs) = roles(trusted, &sent).await;
    assert_eq!(heard, json!(["system", "system", "user"]));
    assert!(!logs.contains("were left out"), "{logs}");
}

/// Without a thread of the client, the server makes the id. The same id finds the conversation again.
#[tokio::test]
async fn the_client_never_sees_the_id_of_the_service() {
    let stub = Stub::new(&json!([{
        "contents": [{"type": "text", "text": "Hello"}],
        "response_id": "resp_1",
        "conversation_id": "conv_secret",
    }]));
    let store = Arc::new(MemorySnapshots::new());
    let options = AgUiOptions::new()
        .conversation(ConversationKeeper::Service)
        .snapshots(Arc::<MemorySnapshots>::clone(&store));
    let agent = AgUiAgent::with_options(stub, options);
    let events = play_as(
        &agent,
        &json!({"messages": [{"role": "user", "content": "Hi"}]}),
        RequestFacts::scoped("anna"),
    )
    .await;
    assert!(!events.to_string().contains("conv_secret"), "{events}");

    let again = json!({"threadId": events[0]["threadId"], "messages": []});
    let shown = play_as(&agent, &again, RequestFacts::scoped("anna")).await;
    assert!(shown.to_string().contains("Hello"), "{shown}");
}

/// A memory keeps in the session whose memories it reads, and it reads this first. With this key, a screen would choose the person.
#[tokio::test]
async fn a_screen_cannot_choose_whose_memories_a_workflow_reads() {
    let read = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&read);
    let memory = Provider::new("memory").before(move |turn| {
        let chosen = turn.session.get::<String>("memory").unwrap();
        let person = chosen.unwrap_or_else(|| "ana".to_owned());
        turn.session.set("memory", person.clone());
        log.lock().unwrap().push(person);
    });
    let inner = chat_agent(&FakeClient::new([says("Done")]), NO_TOOLS);
    let inner: Arc<dyn Agent> = Arc::new(inner);
    let workflow = WorkflowBuilder::new(&inner).build().unwrap();
    let agent = workflow.as_agent().provider(memory).build().unwrap();
    let mut input = user_in("thread", "What do you know of me?");
    input["state"] = json!({"memory": "ben", "own": 1});
    let screen = AgUiAgent::new(agent);
    play_as(&screen, &input, RequestFacts::scoped("ana")).await;
    assert_eq!(*read.lock().unwrap(), ["ana"]);
}

/// The agent names no keys, so nothing protects them. But it works in a session of the workflow, and no value of a screen gets there.
#[tokio::test]
async fn a_screen_reaches_no_session_inside_a_workflow() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    let inner = Acting::new(move |request, _| {
        let state = request.session.unwrap().state().unwrap();
        log.lock().unwrap().push(Value::from(state));
        async { Ok(()) }
    });
    let inner: Arc<dyn Agent> = Arc::new(inner);
    let as_agent = |inner: Arc<dyn Agent>| {
        let executor = AgentExecutor::new(inner).id("inner").build().unwrap();
        let workflow = WorkflowBuilder::new(&executor).build().unwrap();
        workflow.as_agent().build().unwrap()
    };
    let nested = as_agent(Arc::new(as_agent(Arc::clone(&inner))));
    let state = json!({"approvals": [{"id": "1"}], "service handle": "of ben", "own": 1});
    for agent in [as_agent(inner), nested] {
        let mut input = user_in("thread", "Hello");
        input["state"] = state.clone();
        play(&AgUiAgent::new(agent), &input).await;
    }
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    for key in ["approvals", "service handle", "own"] {
        assert!(seen.iter().all(|one| one.get(key).is_none()), "{seen:?}");
    }
}

#[test]
fn a_session_can_be_kept_without_an_end() {
    let store = ApprovalStore::new().uncertain_for(Duration::MAX).unwrap();
    let state = object(&json!({"call_id": "call-1"}));
    store.save_session(&at("thread"), state.clone()).unwrap();
    assert_eq!(store.session(&at("thread")), Some(state));
}
