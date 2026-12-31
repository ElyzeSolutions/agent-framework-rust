use agent_framework_core::types::ErrorKind;
use agent_framework_core::{Session, ToolError};
use agent_framework_harness::ModeProvider;
use agent_framework_harness::mode::Notice;
use agent_framework_testkit::restored;
use serde_json::{Value, json};

use crate::support::{call_json, instructions, messages, try_call, turn};

fn with(names: [&str; 2]) -> ModeProvider {
    let modes = names.map(|name| (name, format!("{name} instructions.")));
    let provider = ModeProvider::with_modes(modes).unwrap();
    provider.with_default("draft").unwrap()
}

fn set(provider: &ModeProvider, session: &Session, mode: &str) {
    let modes = provider.modes();
    let set = modes.change(session, mode, Notice::NextRun);
    assert_eq!(set.unwrap(), mode);
}

#[tokio::test]
async fn set_mode_invalid_mode_throws_async() {
    let turn = turn(&ModeProvider::new(), &Session::new()).await;
    let answer = try_call(&turn, "mode_set", json!({"mode": "foo"})).await;
    let Err(ToolError::Failed(error)) = answer else {
        panic!("The mode is no error: {answer:?}");
    };
    assert!(error.message().starts_with("Invalid mode: foo."));
    let mode = call_json(&turn, "mode_get", json!({})).await;
    assert_eq!(mode, json!({"mode": "plan"}));
}

#[test]
fn public_set_mode_invalid_mode_throws_async() {
    let (provider, session) = (ModeProvider::new(), Session::new());
    let modes = provider.modes();
    let error = modes.change(&session, "foo", Notice::NextRun).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert_eq!(modes.current(&session).unwrap(), "plan");
}

#[test]
fn options_custom_modes_set_mode_validates_against_list_async() {
    let (provider, session) = (with(["draft", "review"]), Session::new());
    set(&provider, &session, "review");
    let modes = provider.modes();
    assert_eq!(modes.current(&session).unwrap(), "review");
    // A usual mode is no mode of this provider.
    modes.change(&session, "plan", Notice::NextRun).unwrap_err();
    assert_eq!(modes.current(&session).unwrap(), "review");
}

#[test]
fn options_duplicate_mode_names_throws() {
    let error = ModeProvider::with_modes([("draft", "First."), ("draft", "Second.")]).unwrap_err();
    assert!(error.message().to_lowercase().contains("duplicate"));
}

#[tokio::test]
async fn public_set_mode_reflected_in_tool_results_async() {
    let (provider, session) = (ModeProvider::new(), Session::new());
    set(&provider, &session, "execute");
    let turn = turn(&provider, &session).await;
    let mode = call_json(&turn, "mode_get", json!({})).await;
    assert_eq!(mode, json!({"mode": "execute"}));
    assert!(instructions(&turn).contains("operating in the execute mode"));
}

/// A new version of the program does not know the mode of an old session.
#[tokio::test]
async fn get_mode_async_falls_back_when_restored_mode_no_longer_configured_async() {
    let session = Session::new();
    set(&with(["draft", "review"]), &session, "review");
    let session = restored(&session);
    let new = with(["draft", "publish"]);
    for _ in 0..2 {
        assert_eq!(new.modes().current(&session).unwrap(), "draft");
    }
    // The old change was from "draft" to "review". It must not be told as one from "draft" to "draft".
    let state: Value = session.get("agent_mode").unwrap().unwrap();
    assert_eq!(state, json!({"current_mode": "draft"}));
    let turn = turn(&new, &session).await;
    assert!(instructions(&turn).contains("draft instructions."));
    assert_eq!(messages(&turn), [""; 0]);
}
