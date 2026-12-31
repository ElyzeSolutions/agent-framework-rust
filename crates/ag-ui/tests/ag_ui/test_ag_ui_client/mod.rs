//! `AGUIChatClient`

mod annotations;
mod cookies;
mod messages;
mod options;
mod rebuilt;
mod streams;
mod tools;

use agent_framework_ag_ui::{AgUiChatClient, RunInput};
use agent_framework_core::ChatOptions;
use agent_framework_core::types::{ErrorKind, JsonMap};
use agent_framework_testkit::{FakeTransport, in_time};
use agent_framework_transport::ServiceError;
use http::{HeaderMap, StatusCode};

use crate::support::*;

/// `ChatOptions(metadata={"thread_id": ..})`
fn in_thread(id: &str) -> ChatOptions {
    ChatOptions {
        metadata: object(&json!({"thread_id": id})),
        ..ChatOptions::default()
    }
}

fn with_extra(extra: &Value) -> ChatOptions {
    ChatOptions {
        extra: object(extra),
        ..ChatOptions::default()
    }
}

/// Asks with streamed and with whole delivery.
fn each_delivery(question: &Question) -> [Question; 2] {
    [question.clone(), question.clone().whole()]
}

#[tokio::test]
async fn test_public_client_preserves_streamed_http_status_error() {
    let body = Gated::with_status(StatusCode::UNAUTHORIZED);
    for question in each_delivery(&asks(&client(body.clone()))) {
        for caller in CALLERS {
            let error = question.ask(caller).await.unwrap_err();
            let cause = error.downcast_ref::<ServiceError>().expect("the status");
            assert_eq!(cause.status, Some(StatusCode::UNAUTHORIZED));
            assert_eq!(error.kind(), ErrorKind::ChatClientInvalidAuth);
            assert_eq!(body.parts(), 0, "nobody reads the body");
        }
    }
}

#[tokio::test]
async fn test_public_client_calls_server_validating_official_run_input() {
    let transport = server(&in_events(&said_as("m1", "Hello")));
    let hello = json!([{"role": "user", "contents": ["Hello"]}]);
    let question = asks(&client(transport.clone())).messages(hello);
    for question in each_delivery(&question) {
        let (updates, answer) = question.ask(Caller::Client).await.unwrap();
        assert_eq!(texts_by_id(&answer), json!([["m1", "Hello"]]));
        let is_streamed = question.delivery == agent_framework_core::Delivery::Streamed;
        assert_eq!(is_filled(&updates), is_streamed);
    }
    let bodies = transport.bodies();
    assert_eq!(bodies.len(), 2);
    for body in bodies {
        let input: RunInput = serde_json::from_value(body.clone()).unwrap();
        assert_eq!((input.state, input.forwarded_props), (None, None));
        // The protocol needs all of these fields, also when they are empty.
        assert_eq!(body["state"], json!(null));
        assert_eq!(body["forwardedProps"], json!(null));
        assert_eq!(body["tools"], json!([]));
        assert_eq!(body["context"], json!([]));
    }
}

mod test_agui_chat_client {
    use super::*;

    #[test]
    fn test_client_initialization() {
        let client = AgUiChatClient::builder("http://localhost:8888/")
            .build()
            .unwrap();
        assert_eq!(client.connection().endpoint(), "http://localhost:8888");
    }

    #[tokio::test]
    async fn test_context_manager_preserves_supplied_http_client() {
        let transport = server(&in_events(&said_as("m1", "ok")));
        let mut headers = HeaderMap::new();
        headers.insert("authorization", "Bearer test-token".parse().unwrap());
        let builder = AgUiChatClient::builder("https://agui.example.test/").headers(headers);
        let client = builder.transport(transport.clone()).build().unwrap();
        let question = asks(&client).options(in_thread("thread_1"));
        let (_, answer) = question.ask(Caller::Client).await.unwrap();
        assert_eq!(texts_by_id(&answer), json!([["m1", "ok"]]));
        drop((client, question));
        // The transport belongs to the program, which can use it again.
        let service = agent_framework_ag_ui::AgUiConnection::new(ENDPOINT, transport.clone());
        post(&service, &agent_framework_ag_ui::RunCall::default())
            .await
            .unwrap();
        assert_eq!(
            transport.sent()[0].headers["authorization"],
            "Bearer test-token"
        );
        assert_eq!(transport.sent().len(), 2);
    }

    #[tokio::test]
    async fn test_get_thread_id_from_metadata() {
        let transport = server(&in_events(&[]));
        let question = asks(&client(transport.clone())).options(in_thread("existing_thread_123"));
        question.ask(Caller::Client).await.unwrap();
        assert_eq!(transport.bodies()[0]["threadId"], "existing_thread_123");
    }

    #[tokio::test]
    async fn test_get_thread_id_generation() {
        let transport = server(&in_events(&[]));
        let question = asks(&client(transport.clone()));
        question.ask(Caller::Client).await.unwrap();
        question.ask(Caller::Client).await.unwrap();
        let ids: Vec<_> = transport
            .bodies()
            .iter()
            .map(|body| text(&body["threadId"]))
            .collect();
        assert!(
            ids.iter()
                .all(|id| id.starts_with("thread_") && id.len() > 7)
        );
        assert_ne!(ids[0], ids[1]);
    }

    #[tokio::test]
    async fn test_get_response_streaming() {
        let delta =
            |text| json!({"type": "TEXT_MESSAGE_CONTENT", "messageId": "msg_1", "delta": text});
        let transport = server(&in_events(&[delta("Hello"), delta(" world")]));
        let (updates, _) = asks(&client(transport)).ask(Caller::Client).await.unwrap();
        assert_eq!(len(&updates), 4);
        assert_eq!(updates[0]["additional_properties"]["thread_id"], "thread_1");
        assert_eq!(updates[1]["contents"][0]["type"], "text");
        assert_eq!(updates[1]["contents"][0]["text"], "Hello");
        assert_eq!(updates[2]["contents"][0]["text"], " world");
    }

    #[tokio::test]
    async fn test_get_response_non_streaming() {
        let transport = server(&in_events(&said_as("msg_1", "Complete response")));
        let question = asks(&client(transport)).whole();
        let (updates, answer) = question.ask(Caller::Client).await.unwrap();
        assert_eq!(updates, json!([]));
        assert_eq!(
            texts_by_id(&answer),
            json!([["msg_1", "Complete response"]])
        );
    }

    #[tokio::test]
    async fn test_non_streaming_response() {
        let delta = json!({"type": "TEXT_MESSAGE_CONTENT", "messageId": "msg_1", "delta": "Hello"});
        let transport = server(&in_events(&[delta]));
        let question = asks(&client(transport)).whole();
        let (_, answer) = question.ask(Caller::Client).await.unwrap();
        assert!(len(&answer["messages"]) > 0);
    }

    #[tokio::test]
    async fn test_run_error_event_preserves_specific_code() {
        let events = json!([
            {"type": "RUN_STARTED", "threadId": "thread_1", "runId": "run_1"},
            {
                "type": "RUN_ERROR",
                "threadId": "thread_1",
                "runId": "run_1",
                "message": "Function invocation is disabled",
                "code": "APPROVAL_INVOCATION_DISABLED",
            },
        ]);
        let question = asks(&client(server(&events)));
        let (updates, _) = question.ask(Caller::Client).await.unwrap();
        let errors = of_type(&contents_in(&updates), "error");
        assert_eq!(len(&errors), 1);
        assert_eq!(errors[0]["message"], "Function invocation is disabled");
        assert_eq!(errors[0]["error_code"], "APPROVAL_INVOCATION_DISABLED");
    }
}
