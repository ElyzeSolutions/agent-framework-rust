//! `OAuthConsentLinkPolicyTests.cs`: the pages that a person can be sent to.

use agent_framework_foundry::toolbox::ConsentOrigins;

#[test]
fn is_allowed_null_allowlist_accepts_any_valid_https_origin() {
    assert!(ConsentOrigins::any().allows("https://external.example/authorize?state=1"));
}

#[test]
fn is_allowed_null_allowlist_rejects_invalid_links() {
    for link in [
        "",
        "http://external.example/authorize",
        "javascript:alert(1)",
        "https://user@external.example/authorize",
        "https://exter nal.example/authorize",
        "https://external.example/authorize\n",
        "https:\\\\external.example/authorize",
        "/relative/authorize",
        "https://",
        "https://external%2eexample/authorize",
        "https://external.example:0x50/authorize",
        "https://external.example:99999/authorize",
        "https://[external]/authorize",
    ] {
        assert!(!ConsentOrigins::any().allows(link), "{link:?}");
    }
}

#[test]
fn is_allowed_empty_allowlist_rejects_every_link() {
    let none = ConsentOrigins::only([""; 0]).unwrap();
    assert!(!none.allows("https://external.example/authorize"));
}

#[test]
fn is_allowed_configured_allowlist_matches_exact_origins() {
    let origins = [
        "https://auth.example.com",
        "https://login.partner.example:8443/",
    ];
    let origins = ConsentOrigins::only(origins).unwrap();
    for (link, expected) in [
        ("https://auth.example.com/authorize?state=1", true),
        ("https://AUTH.example.com/authorize", true),
        ("https://auth.example.com:443/authorize", true),
        ("https://login.partner.example:8443/consent", true),
        ("https://login.partner.example/consent", false),
        ("https://other.example.com/authorize", false),
        ("https://x.auth.example.com/authorize", false),
        ("https://auth.example.com.other.example/authorize", false),
        ("https://auth.example.com?x=1", true),
    ] {
        assert_eq!(origins.allows(link), expected, "{link}");
    }
}

#[test]
fn constructor_invalid_configured_origin_throws() {
    for origin in [
        "http://auth.example.com",
        "https://auth.example.com/path",
        "https://auth.example.com?tenant=1",
        "https://auth.example.com#fragment",
        "auth.example.com",
        "https://*.com",
        "https://*.",
        "https://*",
        "https://a.*.example.com",
    ] {
        let error = ConsentOrigins::only([origin]).unwrap_err();
        assert!(error.message().contains("for consents must be"), "{origin}");
    }
}
