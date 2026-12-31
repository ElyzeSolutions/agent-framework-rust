use agent_framework_foundry_hosting::{RequestContext, RequestScope};

use crate::request::{config, context, scope};

fn refusal(platform: &str, request: &str, user: Option<&str>, call: Option<&str>) -> String {
    let context = context(call, user, request);
    let scope = RequestScope::new(&config(true, platform), &context, Some("caller-supplied"));
    scope.unwrap_err().to_string()
}

#[test]
fn test_hosted_scope_requires_platform_identity() {
    let (user, call) = (Some("user"), Some("call"));
    for platform in ["", "  "] {
        let text = refusal(platform, "sandbox", user, call);
        assert!(text.contains("FOUNDRY_AGENT_SESSION_ID"));
    }
    assert!(refusal("sandbox", "other-sandbox", user, call).contains("does not match"));
    for (user, call) in [
        (None, call),
        (Some(""), call),
        (user, None),
        (user, Some("")),
        (Some(" "), call),
    ] {
        let text = refusal("sandbox", "sandbox", user, call);
        assert!(text.contains("user ID and call ID"));
    }
}

#[test]
fn test_hosted_scope_uses_platform_session_when_request_omits_it() {
    let context = context(Some("call"), Some("user"), "");
    let scope = RequestScope::new(&config(true, "sandbox"), &context, None).unwrap();
    assert_eq!(scope.session_id(), "sandbox");
    assert!(scope.is_hosted());
}

#[test]
fn test_local_scope_can_use_a_local_session_without_hosted_identity() {
    let (config, nobody) = (config(false, "sandbox"), RequestContext::default());
    let scope = RequestScope::new(&config, &nobody, Some("local-session")).unwrap();
    assert_eq!(scope.session_id(), "local-session");
    assert_eq!((scope.user_id(), scope.call_id()), (None, None));
    assert!(!scope.is_hosted());
    let error = RequestScope::new(&config, &nobody, None).unwrap_err();
    assert!(error.to_string().contains("session ID"));
}

#[test]
fn test_store_key_frames_user_and_sandbox_but_not_call_id() {
    let key = |user, sandbox, call| scope(&context(Some(call), Some(user), sandbox)).storage_key();
    let first = key("user/a", "b", "call-1");
    assert_eq!(first, key("user/a", "b", "call-2"));
    assert_ne!(first, key("user", "a/b", "call-1"));
    assert_ne!(first, key("user/a", "other", "call-1"));
    assert_ne!(first, key("other", "b", "call-1"));
    assert_eq!(first.len(), 64);
    assert!(first.bytes().all(|letter| letter.is_ascii_hexdigit()));
    // The key that Python makes for the same two ids.
    let python = "09aa31202cfdf618db17820fbc1afb428deaf434ea984a217c895a10a43b52d9";
    assert_eq!(first, python);
}
