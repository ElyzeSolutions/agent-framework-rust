//! `IsolationKeyProviderTests.cs`

use agent_framework_hosting::Owner;
use agent_framework_hosting::web::OwnerRule;
use http::Request;

#[test]
fn get_isolation_key_async_returns_non_null_key_async() {
    let rule = OwnerRule::new(|_| Owner::new("test-key").ok());
    let request = Request::new(()).into_parts().0;

    assert_eq!(rule.owner(&request).unwrap().as_str(), "test-key");
}

#[test]
fn get_isolation_key_async_returns_null_when_no_key_available_async() {
    let request = Request::new(()).into_parts().0;

    // A blank key is no key.
    for rule in [
        OwnerRule::new(|_| None),
        OwnerRule::new(|_| Owner::new("").ok()),
        OwnerRule::new(|_| Owner::new("   ").ok()),
    ] {
        assert_eq!(rule.owner(&request).unwrap_err().status, 401);
    }
}
