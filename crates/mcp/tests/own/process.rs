//! What a child process gets of this program.

use agent_framework_core::Values;
use agent_framework_core::types::JsonMap;
use agent_framework_mcp::{McpServer, ServerCommand};
use agent_framework_testkit::in_time;

use crate::support::process::SCRIPT;
use crate::support::text;

#[tokio::test]
async fn a_server_does_not_get_the_secrets_of_the_program() {
    // Cargo gives this variable to a test, and it stands for a secret here.
    assert!(std::env::var_os("CARGO_PKG_NAME").is_some());
    let look = r#"GREETING="${CARGO_PKG_NAME:+secret},${PATH:+path},$OWN""#;
    let script = format!("{look}\n{SCRIPT}");
    let command = ServerCommand::new("sh").args(["-c", &script, "server", "modern"]);
    let command = command.env("OWN", "own");
    let cases = [
        (command.clone(), ",path,own"),
        (command.inherit_environment(), "secret,path,own"),
    ];
    for (command, expected) in cases {
        let server = McpServer::stdio("test", command).build().unwrap();
        let values = Values::new();
        let greeting = in_time(server.call_tool("greet", JsonMap::new(), &values)).await;
        assert_eq!(text(&greeting.unwrap()), expected);
        in_time(server.close()).await;
    }
}
