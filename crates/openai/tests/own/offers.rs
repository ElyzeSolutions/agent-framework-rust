//! The tools of the service that a client offers by itself.

use agent_framework_core::ChatClient as _;
use agent_framework_core::types::ErrorKind;
use agent_framework_openai::client::Environment;
use agent_framework_openai::completions::OpenAiChatCompletionClient;
use agent_framework_testkit::tool;

use crate::requests::client;

#[test]
fn the_client_has_the_search_and_the_shell_of_the_service() {
    let client = client();
    let search = client.web_search_tool().unwrap();
    assert_eq!(search.to_json()["type"], "web_search");
    let run = tool("run", &["command"], |_| String::new());
    let shell = client.shell_tool(run).unwrap().unwrap();
    assert_eq!(shell.name(), "run");
    assert_eq!(shell.spec().kind.as_deref(), Some("shell"));
    let error = client.shell_tool(search).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
}

/// Azure refuses a request with the search, so an agent must not get it there.
#[test]
fn chat_completions_have_a_search_but_not_at_azure() {
    let builder = || {
        let builder = OpenAiChatCompletionClient::builder().environment(Environment::empty());
        builder.model("m").api_key("key")
    };
    let client = builder().build().unwrap();
    assert!(client.web_search_tool().is_some());
    let run = tool("run", &["command"], |_| String::new());
    assert!(client.shell_tool(run).unwrap().is_none());
    let azure = builder().azure_endpoint("https://test.openai.azure.com");
    assert!(azure.build().unwrap().web_search_tool().is_none());
}
