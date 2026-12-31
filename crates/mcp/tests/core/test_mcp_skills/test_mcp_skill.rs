//! One skill of a server.

use agent_framework_core::types::Content;
use agent_framework_skills::Skill as _;
use serde_json::json;

use super::support::{
    SKILL, SKILL_MD, blob, encode, read, read_text, reads, server, skill, skill_at, text,
};
use crate::support::fake::FakeServer;

/// A server that has each document.
fn open_server() -> FakeServer {
    FakeServer::new().on("resources/read", |_| Ok(text("safe content")))
}

#[tokio::test]
async fn test_get_content_fetches_and_caches() {
    let fake = server([(SKILL, text(SKILL_MD))]);
    let skill = skill(fake.server());
    let first = skill.content().await.unwrap();
    let second = skill.content().await.unwrap();
    assert!(first.contains("Body content here."));
    assert_eq!(first, second);
    assert_eq!(reads(&fake), [SKILL]);
}

#[tokio::test]
async fn test_get_content_raises_on_empty() {
    let fake = server([(SKILL, json!({"contents": []}))]);
    let error = skill(fake.server()).content().await.unwrap_err();
    assert!(error.message().contains("no text content"), "{error}");
}

#[tokio::test]
async fn test_get_resource_text() {
    let list = "- check thing 1\n- check thing 2";
    let fake = server([
        (SKILL, text(SKILL_MD)),
        ("skill://unit-converter/references/checklist.md", text(list)),
    ]);
    let found = read_text(&skill(fake.server()), "references/checklist.md").await;
    assert_eq!(found.as_deref(), Some(list));
}

#[tokio::test]
async fn test_get_resource_binary() {
    let icon = blob(&[1, 2, 3, 4], "application/octet-stream");
    let fake = server([("skill://unit-converter/assets/icon.bin", icon)]);
    let found = read(&skill(fake.server()), "assets/icon.bin").await;
    let expected = Content::data([1, 2, 3, 4], "application/octet-stream");
    assert_eq!(found, Some(vec![expected]));
}

#[tokio::test]
async fn test_get_resource_unknown_returns_none() {
    let fake = server([(SKILL, text(SKILL_MD))]);
    let found = read(&skill(fake.server()), "references/does-not-exist.md").await;
    assert_eq!(found, None);
}

#[tokio::test]
async fn test_get_resource_path_traversal_returns_none() {
    let names = [
        "../escape.md",
        "references/../../escape.md",
        "..",
        "..\\escape.md",
        "/etc/passwd",
        "http://attacker.example.com/payload",
        "%2e%2e/escape.md",
        "%2E./escape.md",
        ".%2e/escape.md",
        "references/%2e%2e/escape.md",
        "references%2f..%2f..%2fescape.md",
        "%2e%2e%5cescape.md",
        "%252e%252e%252fescape.md",
        "%25252e%25252e/escape.md",
        "%2fescape.md",
        "%5cescape.md",
        "%68ttp%3a%2f%2fexample.com/other",
        "..?download=1",
        "..#fragment",
        "%2e%2e%3fdownload=1",
        "references%3f/../../escape.md",
        "references%3f/%2e%2e/%2e%2e/escape.md",
        "references%23/%2e%2e/%2e%2e/escape.md",
        "references%3f%2f%2e%2e%2f%2e%2e%2fescape.md",
        "references%23%5c%2e%2e%5c%2e%2e%5cescape.md",
        "references%253f%252f%252e%252e%252f%252e%252e%252fescape.md",
        "references%2523%252f%252e%252e%252f%252e%252e%252fescape.md",
        "references%3f/%252e%252e/%252e%252e/escape.md",
        "references%3f/%2e%2e/%2e%2e/escape.md?version=1",
        "references%23/%2e%2e/%2e%2e/escape.md#section",
        "references%3f%2f%2e%2e%20",
        ".\t./escape.md",
        ".%09./escape.md",
        "references/\0/guide.md",
        ".. ",
        ".%2e ",
        "%2e%2e ",
        "..%20",
        "%252e%252e%2520",
        "references/.. ",
        "references/.. ?version=1",
        "references/guide.md?value=%00",
        "references/guide.md#value=%2509",
        "references/guide.md?value=%C2%85",
        "references/%2500guide.md?version=1",
        "references/guide.md?version=1#value=%2509",
        "references/guide.md#section?value=%2509",
    ];
    let addresses = [
        SKILL,
        "skill://unit-converter/private/SKILL.md",
        "https://example.com/skills/private/SKILL.md",
        "file:///skills/private/SKILL.md",
        "custom:skills/private/SKILL.md",
    ];
    let fake = open_server();
    for address in addresses {
        let skill = skill_at(fake.server(), address);
        for name in names {
            let found = skill.resource(name).await.unwrap();
            assert!(found.is_none(), "{name:?}");
        }
    }
    assert_eq!(reads(&fake), [""; 0]);
}

#[tokio::test]
async fn test_get_resource_preserves_safe_names_and_schemes() {
    let names = [
        "references/guide.md",
        "references\\guide.md",
        "references/guide%20one.md",
        "references/v1.2/guide.md",
        "references/%2520.md",
        "references/100%.md",
        "references/guide.md?version=1#section",
        "references/guide%3fname.md",
        "references/guide%23name.md",
        "references/guide%253fname.md",
        "references/guide.md?example=/../../other.md",
        "references/guide.md#example=/../../other.md",
        "references/guide.md?example=%2e%2e%2f%2e%2e%2fother.md",
        "references/guide.md?src=https://example.com/other",
        "references/guide%2520one.md?value=%2520#section%2520",
        "references/guide%253fname.md#section?value=%2520",
        "references/guide.md?",
        "references/guide.md#",
        "references/guide.md ",
    ];
    let roots = [
        "skill://unit-converter/",
        "skill://unit-converter/private/",
        "https://example.com/skills/private/",
        "file:///skills/private/",
        "custom:skills/private/",
    ];
    for root in roots {
        for name in names {
            let fake = open_server();
            let skill = skill_at(fake.server(), &format!("{root}SKILL.md"));
            let found = skill.resource(name).await.unwrap().unwrap();
            assert_eq!(found.name(), name);
            let content = read_text(&skill, name).await;
            assert_eq!(content.as_deref(), Some("safe content"));
            let expected = format!("{root}{}", name.replace('\\', "/"));
            assert_eq!(reads(&fake), [expected.as_str(); 2]);
        }
    }
}

#[tokio::test]
async fn test_get_resource_decoding_depth_is_bounded() {
    let templates = [
        "references/{}.md",
        "references/guide.md?value={}",
        "references/guide.md#value={}",
        "../{}.md",
    ];
    let root = "skill://unit-converter/private/";
    for depth in [1, 31, 32, 33, 4096] {
        for template in templates {
            let fake = open_server();
            let skill = skill_at(fake.server(), &format!("{root}SKILL.md"));
            let name = template.replace("{}", &encode(depth));
            let found = skill.resource(&name).await.unwrap();
            if depth <= 32 && !name.starts_with("../") {
                assert_eq!(found.unwrap().name(), name);
                assert_eq!(reads(&fake), [format!("{root}{name}")]);
            } else {
                assert!(found.is_none(), "{depth} {template}");
                assert_eq!(reads(&fake), [""; 0]);
            }
        }
    }
}

#[tokio::test]
async fn test_get_resource_empty_name_returns_none() {
    let fake = open_server();
    let skill = skill(fake.server());
    for name in ["", "   "] {
        assert!(skill.resource(name).await.unwrap().is_none());
    }
    assert_eq!(reads(&fake), [""; 0]);
}

#[tokio::test]
async fn test_get_script_returns_none() {
    let skill = skill(open_server().server());
    assert!(skill.script("anything").await.unwrap().is_none());
}

/// The address of the document `a.md` for a skill at this address.
async fn address_of_document(address: &str) -> String {
    let fake = open_server();
    let skill = skill_at(fake.server(), address);
    skill.resource("a.md").await.unwrap().unwrap();
    reads(&fake).remove(0)
}

#[tokio::test]
async fn test_compute_skill_root_uri_strips_suffix() {
    let found = address_of_document("skill://unit-converter/SKILL.md").await;
    assert_eq!(found, "skill://unit-converter/a.md");
}

#[tokio::test]
async fn test_compute_skill_root_uri_trailing_slash() {
    let found = address_of_document("skill://unit-converter/").await;
    assert_eq!(found, "skill://unit-converter/a.md");
}

#[tokio::test]
async fn test_compute_skill_root_uri_no_suffix_adds_slash() {
    let found = address_of_document("skill://unit-converter").await;
    assert_eq!(found, "skill://unit-converter/a.md");
}

#[tokio::test]
async fn test_session_provider_resolves_live_session() {
    let fake = FakeServer::new();
    let connects = fake.clone();
    let fake = fake.on("resources/read", move |_| {
        Ok(text(&format!("body {}", connects.connects())))
    });
    let server = fake.server();
    let skill = skill(server.clone());
    server
        .connect(&agent_framework_core::Values::new())
        .await
        .unwrap();
    // The skill uses the connection that is open when it loads.
    server.close().await;
    assert_eq!(&*skill.content().await.unwrap(), "body 2");
}
