//! `TestScopedSessionKey`

use agent_framework_hosting::scoped_session_key;

#[test]
fn test_binds_session_id_to_owner() {
    let key = scoped_session_key("user-a", "session-1").unwrap();

    assert_eq!(key, scoped_session_key("user-a", "session-1").unwrap());
    assert_eq!(key.len(), 64);
    assert!(!key.contains("user-a") && !key.contains("session-1"));
    assert_ne!(key, scoped_session_key("user-b", "session-1").unwrap());
    let split = scoped_session_key("a:b", "c").unwrap();
    assert_ne!(split, scoped_session_key("a", "b:c").unwrap());
    // SHA-256 of `["user-a","session-1"]`, as Python makes it.
    assert_eq!(
        key,
        "7762b2e2827573181c29bf7acb0e0aaf40f84404a781bc3ffdff176ced04781c"
    );
}

#[test]
fn test_rejects_empty_values() {
    for (owner, session_id) in [("", "session-1"), ("user-a", "")] {
        let error = scoped_session_key(owner, session_id).unwrap_err();
        assert!(error.message().contains("non-empty"));
    }
}
