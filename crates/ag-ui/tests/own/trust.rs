//! What a screen must not reach: the identity of a person, the arguments of an approval, and the place of other people.

use std::sync::{Arc, Mutex};

use agent_framework_ag_ui::{AgUiAgent, AgUiOptions, ApprovalStore};
use agent_framework_testkit::{FakeClient, tool};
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
#[ignore = "T1: SERVICE_HANDLES has only the handle, so a screen can choose the user of a hosted agent behind a wrapper"]
async fn a_screen_cannot_choose_the_user_of_a_hosted_agent() {
    let state = json!({
        "foundry_hosted_agent_session_id": "victim-sandbox",
        "foundry_hosted_agent_user_identity": "victim",
        "own": 1,
    });
    assert_eq!(arrives(&state).await, json!({"own": 1}));
}

#[tokio::test]
#[ignore = "T2: the key with which a workflow stops the save of results is not protected"]
async fn a_screen_cannot_switch_off_the_save_of_results() {
    let state = json!({"workflow.defer_computer_function_results": true, "own": 1});
    assert_eq!(arrives(&state).await, json!({"own": 1}));
}

/// The tool is away for a moment, so the question waits again. The screen still shows the first arguments.
#[tokio::test]
#[ignore = "T3: a released approval keeps the edited arguments, so a plain yes runs what the screen does not show"]
async fn a_yes_after_a_released_approval_runs_the_arguments_that_the_screen_shows() {
    let paid = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&paid);
    let pay = tool("pay", &["amount"], move |arguments| {
        log.lock().unwrap().push(arguments["amount"].clone());
        "paid".to_owned()
    });
    let approvals = Arc::new(ApprovalStore::new());
    let with =
        |agent| AgUiAgent::shared(Arc::new(agent), AgUiOptions::new(), Arc::clone(&approvals));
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
#[ignore = "T4: save_session counts the sessions of all scopes, so one person can stop the approvals of the others"]
fn a_full_scope_does_not_stop_another_one() {
    let store = ApprovalStore::new().max_entries(1).unwrap();
    let state = object(&json!({"call_id": "call-1"}));
    store
        .save_session(&at("ann/thread"), state.clone())
        .unwrap();
    assert_eq!(store.save_session(&at("ben/thread"), state), Ok(()));
}
