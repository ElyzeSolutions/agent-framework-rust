//! Which pages for a consent a person can see.

use agent_framework_foundry::toolbox::ConsentOrigins;

const EAST: &str = "https://logic-apis-eastus.consent.azure-apihub.net/login";
/// The places that are allowed without a setting.
const KNOWN: [&str; 2] = [
    "https://*.consent.azure-apihub.net",
    "https://*.consent.azure-apim.net",
];

fn only(origins: &[&str]) -> ConsentOrigins {
    ConsentOrigins::only(origins).unwrap()
}

fn assert_invalid(origins: &[&str]) {
    for origin in origins {
        let error = ConsentOrigins::only([origin]).unwrap_err();
        assert!(
            error.message().to_lowercase().contains("origin"),
            "{origin}"
        );
    }
}

#[test]
fn test_omitted_allowlist_accepts_known_foundry_consent_origins() {
    for link in [
        "https://logic-apis-eastus.consent.azure-apihub.net/login?data=1",
        "https://logic-apis-centralus.consent.azure-apim.net/login",
    ] {
        assert!(ConsentOrigins::default().allows(link));
        assert!(only(&KNOWN).allows(link));
    }
}

#[test]
fn test_omitted_allowlist_rejects_other_origins() {
    for link in [
        "https://external.example/authorize",
        "https://consent.azure-apihub.net/login",
        "https://evil-consent.azure-apihub.net/login",
        "https://logic-apis-eastus.consent.azure-apihub.net.evil.example/login",
        "https://logic-apis-eastus.consent.azure-apihub.net:8443/login",
        "http://logic-apis-eastus.consent.azure-apihub.net/login",
        "javascript:alert(1)",
    ] {
        assert!(!ConsentOrigins::default().allows(link), "{link}");
    }
}

#[test]
fn test_configured_allowlist_replaces_or_extends_the_default() {
    let partner = "https://*.partner.example";
    let replaced = only(&[partner]);
    assert!(replaced.allows("https://login.partner.example/consent"));
    assert!(!replaced.allows("https://partner.example/consent"));
    assert!(!replaced.allows(EAST));
    assert!(only(&[KNOWN[0], KNOWN[1], partner]).allows(EAST));
}

#[test]
fn test_invalid_wildcard_origin_raises() {
    assert_invalid(&[
        "https://*.com",
        "https://*.",
        "https://*.[::1]",
        "https://a.*.example.com",
    ]);
}

#[test]
fn test_empty_allowlist_rejects_all_origins() {
    let none = only(&[]);
    assert!(!none.allows("https://external.example/authorize") && !none.allows(EAST));
}

#[test]
fn test_configured_allowlist_accepts_matching_origins() {
    let origins = only(&[
        "https://auth.example.com",
        "https://login.partner.example:8443",
    ]);
    for link in [
        "https://auth.example.com/authorize?state=1",
        "https://auth.example.com:443/authorize",
        "https://login.partner.example:8443/consent",
    ] {
        assert!(origins.allows(link), "{link}");
    }
}

#[test]
fn test_configured_allowlist_rejects_other_safe_https_origins() {
    assert!(!only(&["https://auth.example.com"]).allows("https://other.example.com/authorize"));
}

#[test]
fn test_configured_allowlist_still_rejects_unsafe_links() {
    let origins = only(&["https://auth.example.com"]);
    assert!(!origins.allows("http://auth.example.com/authorize") && !origins.allows(""));
}

#[test]
fn test_invalid_allowlist_origin_raises() {
    assert_invalid(&[
        "http://auth.example.com",
        "https://auth.example.com/path",
        "https://auth.example.com?tenant=1",
    ]);
}
