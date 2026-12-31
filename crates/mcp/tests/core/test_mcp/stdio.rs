//! A server that is a child process. The server is a small script of the shell.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::Values;
use agent_framework_core::types::JsonMap;
use agent_framework_mcp::{McpServer, McpServerBuilder, Sampling, ServerCommand, Target};
use serde_json::json;

use crate::support::model::FakeModel;
use crate::support::{names, text};

const LIMIT: Duration = Duration::from_secs(20);

/// Answers one request for each line. `$1` is the protocol. Requests of this program have a number as id.
const SCRIPT: &str = r#"
answer() { printf '{"jsonrpc":"2.0","id":%s,%s}\n' "$id" "$1"; }
unknown() { answer '"error":{"code":-32601,"message":"Method not found"}'; }
capabilities='"capabilities":{"tools":{}}'
hints='"resultType":"complete","ttlMs":0,"cacheScope":"private"'
while read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"notifications/'*) ;;
    *'"method":"server/discover"'*)
      if [ "$1" = modern ]; then answer "\"result\":{\"supportedVersions\":[\"2026-07-28\"],$capabilities,$hints}"
      else unknown; fi ;;
    *'"method":"initialize"'*)
      if [ "$1" = modern ]; then unknown
      else answer "\"result\":{\"protocolVersion\":\"2025-11-25\",$capabilities,\"serverInfo\":{\"name\":\"old\",\"version\":\"1\"}}"; fi ;;
    *'"method":"ping"'*) answer '"result":{}' ;;
    *'"method":"tools/list"'*)
      answer "\"result\":{$hints,\"tools\":[{\"name\":\"greet\",\"inputSchema\":{\"type\":\"object\",\"properties\":{}}}]}" ;;
    *'"method":"tools/call"'*)
      if [ "$2" = asks ]; then
        call=$id
        printf '%s\n' '{"jsonrpc":"2.0","id":"sampling-1","method":"sampling/createMessage","params":{"messages":[{"role":"user","content":{"type":"text","text":"What is the capital of France?"}}],"maxTokens":32}}'
        read -r sample
        id=$call
        case "$sample" in
          *'"id":"sampling-1"'*Paris*|*Paris*'"id":"sampling-1"'*) GREETING='The capital is Paris.' ;;
          *) GREETING='no answer of a model' ;;
        esac
      fi
      answer "\"result\":{\"resultType\":\"complete\",\"content\":[{\"type\":\"text\",\"text\":\"${GREETING:-Hello!}\"}],\"isError\":false}" ;;
    *) [ -z "$id" ] || unknown ;;
  esac
done
"#;

fn command(protocol: &str) -> ServerCommand {
    ServerCommand::new("sh").args(["-c", SCRIPT, "server", protocol])
}

fn builder(command: ServerCommand) -> McpServerBuilder {
    McpServer::stdio("test", command)
}

async fn greet(server: &McpServer) -> String {
    let values = Values::new();
    let result = server.call_tool("greet", JsonMap::new(), &values).await;
    text(&result.unwrap())
}

#[tokio::test]
async fn test_mcp_stdio_tool_connects_to_both_protocol_eras() {
    for (protocol, version) in [("modern", "2026-07-28"), ("legacy", "2025-11-25")] {
        let work = async {
            let server = builder(command(protocol)).build().unwrap();
            let values = Values::new();
            let tools = server.tools(&values, None).await.unwrap();
            assert_eq!(names(&tools), ["greet"]);
            let facts = server.facts(&values).await.unwrap();
            assert_eq!(facts.protocol_version.as_deref(), Some(version));
            assert_eq!(greet(&server).await, "Hello!");
            server.close().await;
        };
        tokio::time::timeout(LIMIT, work).await.unwrap();
    }
}

#[tokio::test]
async fn test_mcp_stdio_tool_get_mcp_client_with_env_and_kwargs() {
    let folder = std::env::temp_dir();
    let command = command("modern")
        .env("GREETING", "from the environment")
        .current_dir(folder);
    let server = builder(command).build().unwrap();
    let text = tokio::time::timeout(LIMIT, greet(&server)).await.unwrap();
    assert_eq!(text, "from the environment");
}

#[test]
fn test_local_mcp_stdio_tool_init() {
    let command = ServerCommand::new("python").args(["-m", "server"]);
    let command = command.env("API_KEY", "founder-secret-token");
    let server = builder(command.clone()).description("My tools").build();
    let server = server.unwrap();
    assert_eq!(server.name(), "test");
    assert_eq!(server.description(), Some("My tools"));
    let command_line = "python -m server".to_owned();
    let expected = Target::Process {
        command: command_line,
    };
    assert_eq!(server.target(), &expected);
    assert!(!format!("{command:?}").contains("founder-secret-token"));
}

#[test]
fn test_local_mcp_streamable_http_tool_init() {
    let server = McpServer::http("test", "https://api.example.com/v1/mcp?key=secret");
    let server = server.build().unwrap();
    assert_eq!(server.name(), "test");
    let Target::Http { origin, .. } = server.target() else {
        panic!("{:?}", server.target());
    };
    assert_eq!(origin, "https://api.example.com");
}

#[tokio::test]
async fn test_auto_mode_falls_back_to_legacy_sampling_backchannel() {
    let model = FakeModel::text("Paris");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let notes = Arc::clone(&seen);
    let sampling = Sampling::new(model.client()).approve_with(move |request: &JsonMap| {
        notes.lock().unwrap().push(request["maxTokens"].clone());
        true
    });
    let server = builder(command("legacy").arg("asks"));
    let server = server.sampling(sampling).build().unwrap();
    let text = tokio::time::timeout(LIMIT, greet(&server)).await.unwrap();
    assert_eq!(text, "The capital is Paris.");
    let facts = server.facts(&Values::new()).await.unwrap();
    assert!(facts.is_legacy);
    assert_eq!(*seen.lock().unwrap(), [json!(32)]);
    let request = model.last();
    let messages: Vec<_> = request.messages.visible().collect();
    assert_eq!(messages[0].text(), "What is the capital of France?");
}
