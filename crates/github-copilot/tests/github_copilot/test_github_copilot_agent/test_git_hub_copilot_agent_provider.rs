use agent_framework_core::AgentExt;
use agent_framework_github_copilot::CopilotOptions;
use agent_framework_github_copilot::copilot_sdk::{McpServerConfig, NamedProviderConfig};
use agent_framework_testkit::{in_time, tool};
use serde_json::{Value, json};

use super::{created, options_of, resumed};
use crate::common::{FakeCopilot, tool_names};

const AZURE: &str = "https://my-resource.openai.azure.com";

/// The Azure service with a token.
fn azure(url: &str) -> CopilotOptions {
    let mut provider = NamedProviderConfig::new("own", url).with_provider_type("azure");
    provider.bearer_token = Some("test-token".into());
    CopilotOptions {
        provider: Some(provider),
        ..CopilotOptions::default()
    }
}

/// The only service that Copilot gets. It is the default one, and the models of GitHub are off.
fn provider(options: &Value) -> Value {
    let providers = options["inference"]["providers"].as_array().unwrap();
    assert_eq!(providers.len(), 1);
    assert_eq!(
        options["inference"]["defaultProvider"],
        providers[0]["name"]
    );
    assert_eq!(options["github"]["capi"]["enabled"], false);
    providers[0].clone()
}

fn has_none(options: &Value) -> bool {
    options["inference"].get("providers").is_none() && options["github"].get("capi").is_none()
}

#[tokio::test]
async fn test_provider_passed_to_create_session() {
    let sent = provider(&created(azure(AZURE), CopilotOptions::default()).await);
    assert_eq!(sent["type"], "azure");
    assert_eq!(sent["baseUrl"], AZURE);
    assert_eq!(sent["bearerToken"], "test-token");
}

#[tokio::test]
async fn test_provider_passed_to_resume_session() {
    let sent = provider(&resumed(azure(AZURE), CopilotOptions::default()).await);
    assert_eq!(sent["type"], "azure");
}

#[tokio::test]
async fn test_session_config_excludes_provider_when_not_set() {
    let sent = created(CopilotOptions::default(), CopilotOptions::default()).await;
    assert!(has_none(&sent));
}

#[tokio::test]
async fn test_resume_session_excludes_provider_when_not_set() {
    let sent = resumed(CopilotOptions::default(), CopilotOptions::default()).await;
    assert!(has_none(&sent));
}

#[tokio::test]
async fn test_runtime_provider_takes_precedence() {
    let mut own = NamedProviderConfig::new("run", "https://runtime.openai.com");
    own.provider_type = Some("openai".into());
    own.api_key = Some("runtime-key".into());
    let run = CopilotOptions {
        provider: Some(own),
        ..CopilotOptions::default()
    };
    let sent = provider(&created(azure("https://default.openai.azure.com"), run).await);
    assert_eq!(sent["type"], "openai");
    assert_eq!(sent["baseUrl"], "https://runtime.openai.com");
}

#[test]
fn test_provider_retained_in_default_options() {
    let agent = options_of(CopilotOptions {
        model: Some("gpt-5".into()),
        ..azure(AZURE)
    });
    let provider = agent.options().provider.as_ref().unwrap();
    assert_eq!(provider.provider_type.as_deref(), Some("azure"));
}

#[tokio::test]
async fn test_provider_coexists_with_other_options() {
    let fake = FakeCopilot::usual();
    let server = json!({ "type": "stdio", "command": "echo", "args": ["hello"], "tools": ["*"] });
    let server: McpServerConfig = serde_json::from_value(server).unwrap();
    let options = CopilotOptions {
        model: Some("gpt-5".into()),
        mcp_servers: Some([("test-server".to_owned(), server)].into()),
        ..azure(AZURE)
    };
    let my_tool = tool("my_tool", &["arg"], |_| String::new());
    let builder = fake.builder().tools(vec![my_tool]).options(options);
    in_time(builder.build().unwrap().run("Hi")).await.unwrap();
    let sent = fake.created();
    assert_eq!(provider(&sent)["type"], "azure");
    assert_eq!(sent["model"], "gpt-5");
    assert_eq!(sent["mcp"]["servers"]["test-server"]["command"], "echo");
    assert_eq!(tool_names(&sent), ["my_tool"]);
}
