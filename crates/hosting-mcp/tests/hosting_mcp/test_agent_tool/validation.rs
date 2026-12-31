//! The arguments of a caller against the schema of the program, before anything runs.

use std::sync::Arc;

use agent_framework_agent::SessionStore;
use agent_framework_core::{ChatOptions, Session, StopToken};
use agent_framework_hosting::AgentState;
use agent_framework_hosting_mcp::rmcp::ServiceExt as _;
use agent_framework_hosting_mcp::rmcp::model::{
    CallToolRequestParams, CallToolResult, ErrorCode, ErrorData, ProtocolVersion,
};
use agent_framework_hosting_mcp::rmcp::service::{
    ClientLifecycleMode, ClientServiceExt as _, RoleClient, RunningService, ServiceError,
};
use agent_framework_hosting_mcp::{AgentMcpServer, AgentMcpTool, McpOwnerRule};
use agent_framework_testkit::in_time;
use serde_json::{Value, json};

use crate::common::{Store, ana, arguments, named, recording};

/// The arguments with these changes.
fn with(changes: &Value) -> Value {
    let mut all = json!({
        "task": "hello",
        "audience": "developers",
        "model": "approved-model",
        "max_tokens": 8,
        "store": false,
    });
    for (name, value) in changes.as_object().unwrap() {
        all[name] = value.clone();
    }
    all
}

fn without(name: &str) -> Value {
    let mut all = with(&json!({}));
    all.as_object_mut().unwrap().remove(name);
    all
}

fn valid() -> Vec<Value> {
    vec![
        with(&json!({})),
        with(&json!({"max_tokens": 1})),
        with(&json!({"max_tokens": 3.0})),
        with(&json!({"metadata": {"tags": ["first"], "priority": "low"}, "selection": "auto"})),
        with(&json!({"selection": 2})),
    ]
}

fn invalid() -> Vec<Value> {
    let mut all = vec![Value::Null, json!({})];
    all.extend(["task", "audience", "model", "max_tokens", "store"].map(without));
    let changes = [
        json!({"task": null}),
        json!({"task": 1}),
        json!({"audience": ""}),
        json!({"model": "other-model"}),
        json!({"max_tokens": 0}),
        json!({"max_tokens": 9}),
        json!({"max_tokens": "8"}),
        json!({"max_tokens": true}),
        json!({"max_tokens": 3.5}),
        json!({"store": true}),
        json!({"store": 0}),
        json!({"undeclared": true}),
        json!({"metadata": {}}),
        json!({"metadata": {"tags": [], "priority": "low"}}),
        json!({"metadata": {"tags": [1], "priority": "low"}}),
        json!({"metadata": {"tags": ["first"], "priority": "other"}}),
        json!({"metadata": {"tags": ["first"], "priority": "low", "undeclared": true}}),
        json!({"selection": 0}),
        json!({"session_id": null}),
        json!({"session_id": 1}),
        json!({"session_id": "other"}),
    ];
    all.extend(changes.iter().map(with));
    all
}

fn tool(state: AgentState, has_session: bool) -> AgentMcpTool {
    let metadata = json!({
        "type": "object",
        "properties": {
            "tags": {"type": "array", "minItems": 1, "items": {"type": "string", "minLength": 1}},
            "priority": {"$ref": "#/properties/metadata/$defs/priority"},
        },
        "required": ["tags", "priority"],
        "additionalProperties": false,
        "$defs": {"priority": {"enum": ["low", "high"]}},
    });
    let selection = json!({
        "oneOf": [{"type": "integer", "minimum": 1, "maximum": 3}, {"const": "auto"}],
    });
    let limits = json!({"type": "integer", "minimum": 1, "maximum": 8});
    let mut tool = AgentMcpTool::builder(state)
        .parameter("audience", json!({"type": "string", "minLength": 1}))
        .parameter("metadata", metadata)
        .parameter("selection", selection)
        .option_parameter(
            "model",
            json!({"type": "string", "enum": ["approved-model"]}),
        )
        .option_parameter("max_tokens", limits)
        .option_parameter("store", json!({"type": "boolean", "const": false}))
        .required(["audience", "model", "max_tokens", "store"]);
    if has_session {
        let id = json!({"type": "string", "pattern": "^session-[0-9]+$"});
        tool = tool
            .parameter("session_id", id)
            .session_parameter("session_id");
    }
    tool.build().unwrap()
}

#[derive(Clone, Copy, PartialEq)]
enum Way {
    Direct,
    /// The client asks which version the server has.
    Auto,
    Legacy,
}

type Client = RunningService<RoleClient, ()>;

async fn connect(tool: AgentMcpTool, way: Way) -> (Client, impl Drop + use<>) {
    let server = AgentMcpServer::new([tool], McpOwnerRule::new(|_| Some(ana()))).unwrap();
    let (here, there) = tokio::io::duplex(64 * 1024);
    let task = tokio::spawn(async move {
        let running = server.serve(there).await.unwrap();
        let _ = running.waiting().await;
    });
    let mode = match way {
        Way::Legacy => ClientLifecycleMode::Initialize,
        _ => ClientLifecycleMode::Auto {
            preferred_versions: vec![ProtocolVersion::V_2026_07_28],
            legacy_version: None,
        },
    };
    let client = in_time(().serve_with_lifecycle(here, mode)).await.unwrap();
    (client, StopTask(task))
}

struct StopTask(tokio::task::JoinHandle<()>);

impl Drop for StopTask {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn ask(client: &Client, given: &Value) -> Result<CallToolResult, ErrorData> {
    let mut call = CallToolRequestParams::new("agent");
    call.arguments = arguments(given);
    in_time(client.call_tool(call))
        .await
        .map_err(|error| match error {
            ServiceError::McpError(error) => error,
            other => panic!("{other}"),
        })
}

async fn check(way: Way, session: &str, given: &Value, is_valid: bool) {
    let client = recording();
    let defaults = ChatOptions {
        model: Some("default-model".into()),
        max_tokens: Some(2),
        store: Some(true),
        ..ChatOptions::default()
    };
    let agent = named(&client, "agent").options(&defaults).build().unwrap();
    let store = Store::new();
    let state = AgentState::new(agent).sessions(Arc::<Store>::clone(&store) as _);
    let key = state.key(&ana(), "session-1").unwrap();
    if session == "existing" {
        let known = Session::with_id("known");
        known
            .set("marker", json!({"values": ["unchanged"]}))
            .unwrap();
        state.set_session(&key, &known).await.unwrap();
    }
    let saved = async || {
        let session = store.load(&key).await.unwrap();
        session.map(|session| serde_json::to_value(session).unwrap())
    };
    let before = saved().await;
    store.take_calls();
    let mut given = given.clone();
    if let Some(all) = given.as_object_mut().filter(|_| session != "none") {
        all.entry("session_id").or_insert("session-1".into());
    }
    let tool = tool(state, session != "none");

    let result = if way == Way::Direct {
        let stop = StopToken::new();
        in_time(tool.call_tool(&ana(), "agent", arguments(&given), &stop)).await
    } else {
        let (server, _task) = connect(tool.clone(), way).await;
        let version = &server.peer_info().unwrap().protocol_version;
        let expected = if way == Way::Auto {
            "2026-07-28"
        } else {
            "2025-11-25"
        };
        assert_eq!(version.as_str(), expected);
        let tools = in_time(server.list_tools(None)).await.unwrap().tools;
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "agent");
        let own = tool.definition().await.unwrap();
        assert_eq!(tools[0].input_schema, own.input_schema);
        ask(&server, &given).await
    };

    let calls = store.take_calls();
    if !is_valid {
        let error = result.expect_err(&given.to_string());
        assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
        assert!(calls.is_empty(), "{given}: {calls:?}");
        assert_eq!(client.calls(), 0);
        assert_eq!(saved().await, before);
        return;
    }
    let result = result.unwrap_or_else(|error| panic!("{given}: {error}"));
    assert_eq!(result.is_error, Some(false));
    assert!(!result.content.is_empty());
    let requests = client.requests();
    assert_eq!(requests.len(), 1);
    let options = &requests[0].options;
    assert_eq!(options.model.as_deref(), Some("approved-model"));
    let tokens = given["max_tokens"].as_f64().unwrap();
    assert_eq!(options.max_tokens.map(f64::from), Some(tokens));
    assert_eq!(options.store, Some(false));
    for name in ["audience", "metadata", "selection", "session_id"] {
        assert!(!options.extra.contains_key(name), "{name}");
    }
    assert!(options.metadata.is_empty());
    // Python saves a new session two times, before and after the run.
    let expected: &[&str] = if session == "none" {
        &[]
    } else {
        &["load", "save"]
    };
    assert_eq!(calls, expected);
}

async fn check_all(way: Way) {
    for session in ["none", "new", "existing"] {
        for given in valid() {
            check(way, session, &given, true).await;
        }
        for given in invalid() {
            check(way, session, &given, false).await;
        }
    }
}

#[tokio::test]
async fn test_agent_tool_validates_schema_before_execution() {
    for way in [Way::Direct, Way::Auto, Way::Legacy] {
        check_all(way).await;
    }
}
