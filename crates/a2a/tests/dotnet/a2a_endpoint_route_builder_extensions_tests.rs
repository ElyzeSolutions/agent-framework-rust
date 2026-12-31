//! A server over HTTP.

use std::sync::Arc;

use agent_framework_a2a::protocol::AgentCapabilities;
use agent_framework_a2a::{A2AExecutor, A2AServer, A2AServerBuilder, Answers};
use serde_json::{Value, json};

use crate::fake_agent::FakeAgent;
use crate::isolation_key_scoped_task_store_tests::Spy;
use crate::site::{Answered, Site, card, parts, text, with};

fn server(agent: &FakeAgent) -> A2AServerBuilder {
    A2AServer::builder(A2AExecutor::builder(agent.clone()).build().unwrap())
}

/// Sends a message over one of the two bindings.
async fn send(site: &Site, json_rpc: bool, streaming: bool, params: &Value) -> Answered {
    if json_rpc {
        let method = if streaming {
            "SendStreamingMessage"
        } else {
            "SendMessage"
        };
        return site.call("", method, params).await;
    }
    let path = if streaming {
        "/message:stream"
    } else {
        "/message:send"
    };
    site.ask("", path, Some(params)).await
}

const BOTH: [bool; 2] = [false, true];

/// The error of an answer: its number in JSON-RPC, or its reason in HTTP+JSON.
fn is_error(answered: &Answered, json_rpc: bool, code: i32, reason: &str) {
    let json = answered.json();
    if json_rpc {
        assert_eq!(answered.status, 200);
        assert_eq!(json["error"]["code"], code, "{json}");
    } else {
        assert!(answered.status >= 400, "{answered:?}");
        assert!(json.to_string().contains(reason), "{json}");
    }
}

#[tokio::test]
async fn map_a2a_default_handler_sends_messages_without_resolving_task_store_async() {
    let spy = Spy::default();
    let server = server(&FakeAgent::saying("Reply")).answers(Answers::Messages);
    let server = server.task_store(Arc::new(spy.clone())).build();
    let site = Site::of(&server).await;
    let params = with(
        text("Hello"),
        "/message/contextId",
        json!("conversation-id"),
    );
    for json_rpc in BOTH {
        for streaming in BOTH {
            let answered = send(&site, json_rpc, streaming, &params).await;
            assert_eq!(answered.status, 200);
            let kind = match (streaming, json_rpc) {
                (true, _) => "text/event-stream",
                (_, true) => "application/json",
                _ => "application/a2a+json",
            };
            assert!(answered.kind.starts_with(kind), "{}", answered.kind);
            let payload = if streaming {
                let mut events = answered.events();
                assert_eq!(events.len(), 1);
                events.remove(0)
            } else {
                answered.json()
            };
            let payload = if json_rpc {
                &payload["result"]
            } else {
                &payload
            };
            assert_eq!(payload["message"]["contextId"], "conversation-id");
            assert_eq!(payload["message"]["parts"], json!([{"text": "Reply"}]));
        }
    }
    assert_eq!(spy.seen().len(), 0);
}

#[tokio::test]
async fn map_a2a_default_handler_rejects_task_operations_before_invoking_agent_async() {
    let agent = FakeAgent::saying("Reply");
    let server = server(&agent).answers(Answers::Messages).build();
    let site = Site::of(&server).await;
    let refused = |answered: &Answered, json_rpc| {
        let code = agent_framework_a2a::protocol::error_code::UNSUPPORTED_OPERATION;
        is_error(answered, json_rpc, code, "UNSUPPORTED_OPERATION");
    };
    let id = json!({"id": "task-id"});
    for (method, path, body) in [
        ("GetTask", "/tasks/task-id", None),
        ("ListTasks", "/tasks", None),
        ("CancelTask", "/tasks/task-id:cancel", Some(&id)),
        ("SubscribeToTask", "/tasks/task-id:subscribe", None),
    ] {
        refused(&site.call("", method, &id).await, true);
        refused(&site.ask("", path, body).await, false);
    }
    let to_task = with(text("Hello"), "/message/taskId", json!("task-id"));
    let refers = with(
        text("Hello"),
        "/message/referenceTaskIds",
        json!(["task-id"]),
    );
    for json_rpc in BOTH {
        for streaming in BOTH {
            refused(&send(&site, json_rpc, streaming, &to_task).await, json_rpc);
            refused(&send(&site, json_rpc, streaming, &refers).await, json_rpc);
        }
    }
    assert_eq!(agent.requests().len(), 0);
}

fn capabilities(streaming: bool) -> AgentCapabilities {
    AgentCapabilities {
        streaming: Some(streaming),
        ..AgentCapabilities::default()
    }
}

#[tokio::test]
async fn map_a2a_with_server_options_rejects_unsupported_requests_before_invoking_handler_async() {
    use agent_framework_a2a::protocol::error_code::{
        CONTENT_TYPE_NOT_SUPPORTED, UNSUPPORTED_OPERATION,
    };
    for answers in [Answers::Tasks, Answers::Messages] {
        for json_rpc in BOTH {
            for (streaming, can_stream) in [(false, false), (true, false), (true, true)] {
                let agent = FakeAgent::saying("Reply");
                let server = server(&agent).answers(answers.clone());
                let server = server.card(card(capabilities(can_stream)));
                let site = Site::of(&server.input_modes(["text/plain"]).build()).await;
                let is_off = streaming && !can_stream;
                let (params, code, reason) = if is_off {
                    (
                        text("Hello"),
                        UNSUPPORTED_OPERATION,
                        "UNSUPPORTED_OPERATION",
                    )
                } else {
                    let image = json!([{"raw": "AQID", "mediaType": "image/png"}]);
                    let reason = "CONTENT_TYPE_NOT_SUPPORTED";
                    (parts(&image), CONTENT_TYPE_NOT_SUPPORTED, reason)
                };
                let answered = send(&site, json_rpc, streaming, &params).await;
                is_error(&answered, json_rpc, code, reason);
                assert_eq!(agent.requests().len(), 0);
            }
        }
    }
}

#[tokio::test]
async fn map_a2a_with_server_options_accepts_text_and_explicitly_enabled_streaming_async() {
    for json_rpc in BOTH {
        for streaming in BOTH {
            let agent = FakeAgent::saying("Reply");
            let server = server(&agent).card(card(capabilities(streaming)));
            let site = Site::of(&server.input_modes(["text/plain"]).build()).await;
            let answered = send(&site, json_rpc, streaming, &text("Hello")).await;
            assert_eq!(answered.status, 200);
            assert!(answered.text.contains("Reply"));
            assert_eq!(agent.requests().len(), 1);
            let card = site.ask("", "/.well-known/agent-card.json", None).await;
            assert_eq!(card.status, 200);
            assert_eq!(card.json()["capabilities"]["streaming"], streaming);
            assert_eq!(card.json()["defaultInputModes"], json!(["text/plain"]));
        }
    }
}

#[tokio::test]
async fn map_a2a_http_json_with_agent_builder_maps_protocol_endpoints() {
    let server = server(&FakeAgent::saying("Reply")).build();
    let site = Site::start(axum::Router::new().nest("/a2a", server.http_json())).await;
    let hello = text("Hello");
    for path in ["/a2a/message:send", "/a2a/message:stream"] {
        assert_eq!(site.ask("", path, Some(&hello)).await.status, 200, "{path}");
    }
    let tasks = site.ask("", "/a2a/tasks", None).await.json();
    let id = tasks["tasks"][0]["id"].as_str().unwrap();
    let path = format!("/a2a/tasks/{id}");
    assert_eq!(site.ask("", &path, None).await.json()["id"], id);
    // Without a card there is no address for one.
    for path in [
        "/a2a/card",
        "/a2a/.well-known/agent-card.json",
        "/message:send",
    ] {
        assert_eq!(site.ask("", path, None).await.status, 404, "{path}");
    }
}

#[tokio::test]
async fn map_a2a_http_json_multiple_agents_succeeds() {
    let one = server(&FakeAgent::saying("One")).build();
    let other = server(&FakeAgent::saying("Other")).build();
    let router = axum::Router::new()
        .nest("/custom/one", one.router())
        .nest("/custom/other", other.router());
    let site = Site::start(router).await;
    for (path, reply) in [("/custom/one", "One"), ("/custom/other", "Other")] {
        let path = format!("{path}/message:send");
        let answered = site.ask("", &path, Some(&text("Hello"))).await.json();
        assert_eq!(answered["task"]["artifacts"][0]["parts"][0]["text"], reply);
        let tasks = path.replace("message:send", "tasks");
        let tasks = site.ask("", &tasks, None).await.json();
        assert_eq!(tasks["tasks"].as_array().unwrap().len(), 1);
    }
}
