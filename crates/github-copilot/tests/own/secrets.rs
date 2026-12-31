//! No secret is in a log, in an error or in `Debug`, and nobody writes the state of a provider by accident.

use agent_framework_agent::SessionHistory;
use agent_framework_core::{Agent, AgentExt, History};
use agent_framework_github_copilot::copilot_sdk::{McpServerConfig, NamedProviderConfig};
use agent_framework_github_copilot::{CopilotOptions, ProgramOptions};
use agent_framework_testkit::{Logs, in_time};
use serde_json::json;

use crate::common::{FakeCopilot, Step, program};

/// A host must not let a screen write the state of a provider.
#[test]
fn a_host_can_ask_for_the_keys_of_the_providers() {
    let history = History::new(SessionHistory::new());
    let agent = FakeCopilot::usual().builder().context_provider(history);
    let agent = agent.build().unwrap();
    assert_eq!(agent.provider_keys(), ["in_memory"]);
    assert_eq!(agent.history_keys(), ["in_memory"]);
}

const SECRET: &str = "sk-secret";

#[tokio::test]
async fn debug_and_logs_show_only_names() {
    let logs = Logs::start();
    let server =
        json!({ "type": "stdio", "command": "docs", "env": { "KEY": SECRET }, "tools": ["*"] });
    let server: McpServerConfig = serde_json::from_value(server).unwrap();
    let provider = json!({ "name": "own", "baseUrl": "https://example.com", "apiKey": SECRET });
    let provider: NamedProviderConfig = serde_json::from_value(provider).unwrap();
    let options = CopilotOptions {
        mcp_servers: Some([("docs".to_owned(), server)].into()),
        provider: Some(provider),
        ..CopilotOptions::default()
    };
    let options = options.with_session(|all| all.github.token = Some(SECRET.to_owned()));
    let program = ProgramOptions {
        env: [("DOCS_KEY".to_owned(), SECRET.to_owned())].into(),
        ..program()
    };
    let fake = FakeCopilot::usual();
    let agent = fake.builder().options(options).program(program);
    let agent = agent.build().unwrap();
    in_time(agent.run("Hi")).await.unwrap();
    // Copilot gets them.
    assert!(fake.created().to_string().contains(SECRET));
    let shown = format!("{agent:?} {:?}", fake.commands());
    for name in ["DOCS_KEY", "docs", "own"] {
        assert!(shown.contains(name), "{shown}");
    }
    assert!(!shown.contains(SECRET), "{shown}");
    assert!(!format!("{:?}", logs.lines()).contains(SECRET));
}

#[tokio::test]
async fn an_error_does_not_show_a_broken_message() {
    let logs = Logs::start();
    let body = format!(r#"{{"key": "{SECRET}", "#);
    let broken = format!("Content-Length: {}\r\n\r\n{body}", body.len());
    let fake = FakeCopilot::saying([Step::Raw(broken.into_bytes())]);
    let error = in_time(fake.agent().run("Hi")).await.unwrap_err();
    assert!(!format!("{error} {error:?}").contains(SECRET));
    assert!(!format!("{:?}", logs.lines()).contains(SECRET));
}
