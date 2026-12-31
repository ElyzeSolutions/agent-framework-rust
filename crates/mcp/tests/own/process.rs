//! What a child process gets of this program, and what the program says about it.

use std::io;

use agent_framework_core::Values;
use agent_framework_core::types::{Error, JsonMap};
use agent_framework_mcp::{McpServer, ServerCommand, Target};
use agent_framework_testkit::in_time;

use crate::support::process::SCRIPT;
use crate::support::record::Recorder;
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

async fn failed_start(command: ServerCommand) -> Error {
    let server = McpServer::stdio("test", command).build().unwrap();
    let values = Values::new();
    in_time(server.connect(&values)).await.unwrap_err()
}

/// Some servers take their key only as an argument.
#[tokio::test]
async fn the_arguments_of_a_command_are_in_no_message() {
    const KEY: &str = "very-secret-key";
    let (recorder, _guard) = Recorder::start();
    let one = ServerCommand::new("/no/such/server").arg(KEY);
    let two = one.clone().arg(format!("--key={KEY}"));
    for (command, expected) in [
        (one, "/no/such/server (1 argument)"),
        (two, "/no/such/server (2 arguments)"),
    ] {
        assert_eq!(command.to_string(), expected);
        let builder = McpServer::stdio("test", command.clone());
        let server = builder.traces_sensitive_data(true).build().unwrap();
        let Target::Process { command: target } = server.target() else {
            panic!("{:?}", server.target());
        };
        assert_eq!(target, expected);
        let error = in_time(server.connect(&Values::new())).await.unwrap_err();
        let start = format!("Failed to create MCP session for server '{expected}': ");
        assert!(error.message().starts_with(&start), "{error}");
        let texts = format!("{command:?} {command:#?} {server:?} {error} {error:?}");
        assert!(!texts.contains(KEY), "{texts}");
    }
    let log = recorder.everything();
    assert!(!log.contains(KEY), "{log}");
}

#[test]
fn a_command_without_arguments_is_only_its_program() {
    assert_eq!(ServerCommand::new("server").to_string(), "server");
}

#[tokio::test]
async fn a_failed_start_has_the_cause_of_the_system() {
    let error = failed_start(ServerCommand::new("/no/such/server")).await;
    let cause = error.downcast_ref::<io::Error>().expect("no cause");
    assert_eq!(cause.kind(), io::ErrorKind::NotFound);
    assert!(error.message().contains(&cause.to_string()), "{error}");

    #[cfg(unix)]
    {
        // A file that is no program.
        let error = failed_start(ServerCommand::new("/etc/hosts")).await;
        let cause = error.downcast_ref::<io::Error>().expect("no cause");
        assert_eq!(cause.kind(), io::ErrorKind::PermissionDenied);
    }
}
