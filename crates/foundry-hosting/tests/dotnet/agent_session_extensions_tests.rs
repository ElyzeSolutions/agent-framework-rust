//! `AgentSessionExtensionsTests.cs`: the user that a session belongs to.

use agent_framework_core::Session;
use agent_framework_core::types::ErrorKind;
use agent_framework_foundry_hosting::{bind_hosted_user, hosted_user_id};
use serde_json::{from_value, json, to_value};

#[test]
fn get_foundry_hosted_user_id_returns_null_when_absent() {
    assert_eq!(hosted_user_id(&Session::new()), None);
}

#[test]
fn set_hosted_user_id_then_get_foundry_hosted_user_id_round_trips() {
    let session = Session::new();
    bind_hosted_user(&session, "alice").unwrap();
    // The next request of the same user reads the session from a store.
    let saved: Session = from_value(to_value(&session).unwrap()).unwrap();
    bind_hosted_user(&saved, "alice").unwrap();
    assert_eq!(hosted_user_id(&saved).unwrap(), "alice");
}

/// Sessions live longer than a version of this crate, so the name of the value stays.
#[test]
fn get_foundry_hosted_user_id_reads_existing_state_key() {
    let saved = json!({"session_id": "one", "state": {"_foundry_hosted_user_id": "alice"}});
    let session: Session = from_value(saved).unwrap();
    assert_eq!(hosted_user_id(&session).unwrap(), "alice");
}

#[test]
fn set_hosted_user_id_null_or_whitespace_throws() {
    for blank in ["", "   "] {
        let session = Session::new();
        let error = bind_hosted_user(&session, blank).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert_eq!(hosted_user_id(&session), None);
    }
}

#[test]
fn set_hosted_user_id_second_write_throws() {
    let session = Session::new();
    bind_hosted_user(&session, "alice").unwrap();
    let error = bind_hosted_user(&session, "bob").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidAuth);
    let text = format!("{error} {error:?}");
    assert!(!text.contains("alice") && !text.contains("bob"));
    assert_eq!(hosted_user_id(&session).unwrap(), "alice");
}
