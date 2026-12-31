//! No secret is in an error or in `Debug`.

use agent_framework_claude::ClaudeOptions;
use agent_framework_core::AgentExt;
use agent_framework_testkit::in_time;
use serde_json::json;

use crate::fake::{FakeClaude, options, turn};

#[tokio::test]
async fn debug_shows_only_names() {
    let secret = "sk-secret";
    let servers = json!({ "docs": { "env": { "KEY": secret } } });
    let options = ClaudeOptions {
        env: [("DOCS_KEY".to_owned(), secret.to_owned())].into(),
        mcp_servers: servers.as_object().unwrap().clone(),
        settings: Some(json!({ "apiKeyHelper": secret }).to_string()),
        ..options()
    };
    let fake = FakeClaude::saying(turn("ok", "s-1"));
    let agent = fake.builder().options(options).build().unwrap();
    in_time(agent.run("Hi")).await.unwrap();
    let shown = format!("{agent:?} {:?}", fake.commands());
    assert!(
        shown.contains("DOCS_KEY") && shown.contains("docs"),
        "{shown}"
    );
    assert!(!shown.contains(secret), "{shown}");
}

#[tokio::test]
async fn an_error_does_not_show_a_broken_line() {
    let fake = FakeClaude::saying([json!(r#"{"key": "sk-secret", "#)]);
    let error = in_time(fake.agent().run("Hi")).await.unwrap_err();
    assert!(!format!("{error} {error:?}").contains("sk-secret"));
}
