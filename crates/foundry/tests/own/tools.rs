//! Tools of the service with odd settings.

use agent_framework_core::types::{Content, ErrorKind};
use agent_framework_core::{ChatClient as _, Tool};
use agent_framework_foundry::tools::{
    A2aAgent, BingGrounding, BingSettings, CodeInterpreter, HostedMcpServer, MemorySearch,
};
use agent_framework_testkit::Logs;
use serde_json::{Value, json};

use crate::foundry::{body_of, client, raw_tool, sent_tool};
use crate::requests::{hello, map, open};

fn interpreter(file: impl Into<agent_framework_foundry::tools::FileId>) -> CodeInterpreter {
    CodeInterpreter {
        file_ids: vec![file.into()],
        ..CodeInterpreter::default()
    }
}

#[test]
fn a_file_is_an_id_or_a_hosted_file() {
    let mut tool = interpreter(Content::hosted_file("file_1"));
    tool.container = map(json!({"memory_limit": "4g"}));
    let tool = Tool::try_from(tool).unwrap();
    let container = json!({"type": "auto", "memory_limit": "4g", "file_ids": ["file_1"]});
    assert_eq!(tool.to_json()["container"], container);
    for (file, text) in [
        (interpreter(""), "must not contain empty strings"),
        (interpreter(Content::hosted_file("")), "empty strings"),
        (
            interpreter(Content::text("x")),
            "Unsupported Content type 'text'",
        ),
    ] {
        let error = Tool::try_from(file).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.message().contains(text), "{error}");
    }
}

#[test]
fn headers_that_are_not_sent_give_a_warning_without_their_value() {
    let logs = Logs::start();
    let tool = HostedMcpServer {
        name: "git hub".into(),
        project_connection_id: Some("conn".into()),
        headers: [("Authorization".to_owned(), "Bearer secret".to_owned())].into(),
        more: map(json!({"server_label": "other", "tunnel": 1})),
        ..HostedMcpServer::default()
    };
    let tool = Tool::try_from(tool).unwrap();
    let expected = json!({
        "type": "mcp",
        "server_label": "git_hub",
        "project_connection_id": "conn",
        "tunnel": 1,
    });
    assert_eq!(Value::Object(tool.to_json()), expected);
    let [warning] = <[_; 1]>::try_from(logs.warnings()).unwrap();
    assert!(warning.contains("git hub") && !warning.contains("secret"));
}

#[test]
fn a_named_setting_wins_over_an_open_one() {
    let more = json!({"project_connection_id": "wrong", "count": 1, "new": true});
    let tool = Tool::from(BingGrounding {
        connection_id: "conn".into(),
        settings: BingSettings {
            count: Some(2),
            more: map(more),
            ..BingSettings::default()
        },
    });
    let configuration = json!({"project_connection_id": "conn", "count": 2, "new": true});
    let expected = json!([configuration]);
    let tool = tool.to_json();
    assert_eq!(tool["bing_grounding"]["search_configurations"], expected);
}

#[test]
fn a_function_in_the_form_of_the_service_keeps_its_name() {
    for kind in ["function", "custom"] {
        let tool = json!({"type": kind, "name": "f", "description": "d"});
        let options = open(json!({"tools": [tool]}));
        assert_eq!(body_of(&hello(options)).unwrap()["tools"][0], tool);
    }
    let odd = raw_tool(json!({"type": null, "name": "f", "x": 1}));
    assert_eq!(sent_tool(odd).unwrap(), json!({"type": null, "x": 1}));
}

#[test]
fn debug_shows_no_key_and_no_person() {
    let address = || Some("https://test.example/x?key=private".to_owned());
    let mcp = HostedMcpServer {
        url: address(),
        ..HostedMcpServer::default()
    };
    let agent = A2aAgent {
        base_url: address(),
        ..A2aAgent::default()
    };
    let memory = MemorySearch {
        scope: "private".to_owned(),
        ..MemorySearch::default()
    };
    let shown = format!("{mcp:?} {agent:?} {memory:?}");
    assert!(shown.contains("test.example"), "{shown}");
    assert!(!shown.contains("private"), "{shown}");
}

#[test]
fn the_client_offers_the_search_and_the_shell_of_the_service() {
    let client = client();
    let search = client.web_search_tool().unwrap();
    assert_eq!(sent_tool(search).unwrap()["type"], "web_search");
    let run = agent_framework_testkit::tool("run", &["command"], |_| String::new());
    let shell = client.shell_tool(run).unwrap().unwrap();
    assert_eq!(shell.spec().kind.as_deref(), Some("shell"));
}
