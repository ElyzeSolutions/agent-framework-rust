//! A client with telemetry around it offers the same tools as before.

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{ChatClient, ChatRequest, ChatStream, ClientInfo, Tool};
use agent_framework_telemetry::{LoggedClient, ObservedClient};
use agent_framework_testkit::{FakeClient, say, tool};

/// A client with a search and a shell.
struct Offers(FakeClient);

impl ChatClient for Offers {
    fn info(&self) -> &ClientInfo {
        self.0.info()
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        self.0.respond(request)
    }

    fn web_search_tool(&self) -> Option<Tool> {
        Some(Tool::service(JsonMap::new()))
    }

    fn shell_tool(&self, tool: Tool) -> Result<Option<Tool>> {
        Ok(Some(tool.with_kind("shell")))
    }
}

fn check(client: &dyn ChatClient) {
    assert!(client.web_search_tool().is_some());
    let run = tool("run", &["command"], |_| String::new());
    let shell = client.shell_tool(run).unwrap().unwrap();
    assert_eq!(shell.spec().kind.as_deref(), Some("shell"));
}

#[test]
fn the_wrappers_hide_no_tool_of_the_service() {
    let client = || Offers(FakeClient::new([say("ok")]));
    check(&ObservedClient::new(client()));
    check(&LoggedClient::new(client()));
}
