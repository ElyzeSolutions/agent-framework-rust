//! `FeatureUsageActivationTests.cs` of the project for MCP. The numbers are the ones of Python: 3 and 16, not 14 and 19.

use agent_framework_core::Values;
use agent_framework_core::telemetry::FreshProcess;
use agent_framework_mcp::{McpSkillCatalog, McpSkillsSource};
use agent_framework_skills::{SkillsSource, SkillsSourceContext};

use crate::support::fake::{FakeServer, tool};

#[tokio::test]
async fn list_agent_tools_with_tasks_async_activates_core_mcp_async() {
    let process = FreshProcess::start();
    let fake = FakeServer::new().with_tools([tool("tool")]);
    let server = fake.server();
    assert_eq!(process.token(), None);
    server.tools(&Values::new(), None).await.unwrap();
    assert_eq!(process.token().as_deref(), Some("v1.8"));
}

/// The skills alone do not count as the use of tools.
#[tokio::test]
async fn mcp_skills_source_activates_only_when_loaded_async() {
    async fn check(source: impl SkillsSource, process: FreshProcess) {
        assert_eq!(process.token(), None);
        // A server without skills is enough.
        let _ = source.skills(&SkillsSourceContext::default()).await;
        assert_eq!(process.token().as_deref(), Some("v1.10000"));
    }
    let process = FreshProcess::start();
    check(McpSkillsSource::new(FakeServer::new().server()), process).await;
    let process = FreshProcess::start();
    check(McpSkillCatalog::new(FakeServer::new().server()), process).await;
}
