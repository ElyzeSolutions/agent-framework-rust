use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{ErrorKind, Message};
use agent_framework_core::{
    ChatClient, ChatContext, ChatOptions, Environment, Middleware, MiddlewareFuture, MiddlewareSet,
    Next,
};
use agent_framework_engine::{LoopConfig, LoopRequest, ToolLoop};
use agent_framework_ollama::OllamaChatClient;
use serde_json::json;

use crate::service::{
    Server, answer, ask, builder, call, client_of, environment, hello_world, run, test_answer,
    whole_answer, with_tools,
};

/// The connection ends with the last client. A transport of the program lives on, because the program still has it.
#[test]
fn test_ollama_client_context_ownership() {
    use agent_framework_transport::{
        BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
    };
    struct Counted(#[expect(dead_code, reason = "only its life counts")] Arc<()>);
    impl Transport for Counted {
        fn send(
            &self,
            _: TransportRequest,
        ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
            unreachable!("nothing is sent")
        }
    }
    let alive = Arc::new(());
    let held = Counted(Arc::clone(&alive));
    let own = builder().connect_with(move |_| Ok(held)).build().unwrap();
    let second = own.clone();
    drop(own);
    assert_eq!(Arc::strong_count(&alive), 2);
    drop(second);
    assert_eq!(Arc::strong_count(&alive), 1);

    let server = Server::whole(test_answer());
    drop(client_of(&server));
    assert!(ask(&server, ChatOptions::default()).is_ok());
}

#[test]
fn test_agent_accepts_ollama_chat_client() {
    let client: Arc<dyn ChatClient> = Arc::new(client_of(&Server::default()));
    let agent = ChatAgent::builder_with(Arc::clone(&client)).instructions("test agent");
    assert!(Arc::ptr_eq(agent.build().unwrap().client(), &client));
}

#[test]
fn test_init() {
    let client = OllamaChatClient::builder()
        .environment(environment())
        .build()
        .unwrap();
    assert_eq!(client.model(), "test");
    assert_eq!(client.service_url(), "http://localhost:12345");
}

#[test]
fn test_init_client() {
    let server = Server::whole(test_answer());
    let client = client_of(&server);
    assert_eq!(client.model(), "test");
    ask(&server, ChatOptions::default()).unwrap();
    assert_eq!(server.request().path, "api/chat");
}

#[test]
fn test_service_url() {
    let client = builder()
        .host("http://ollama.example:9999")
        .build()
        .unwrap();
    assert_eq!(client.service_url(), "http://ollama.example:9999");
}

#[test]
fn test_with_invalid_settings() {
    let builder = OllamaChatClient::builder().environment(Environment::empty());
    let error = builder.host("http://localhost:12345").build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    assert!(error.message().contains("Required setting 'model'"));
}

/// In Rust the loop has the middleware, and it runs around each call of the client.
#[test]
fn test_chat_middleware() {
    struct Count(Arc<AtomicU32>);
    impl Middleware<ChatContext> for Count {
        fn handle<'a>(
            &'a self,
            context: &'a mut ChatContext,
            next: Next<'a, ChatContext>,
        ) -> MiddlewareFuture<'a, ChatContext> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Box::pin(async move { next.run(context).await })
        }
    }
    let count = Arc::new(AtomicU32::new(0));
    let config = LoopConfig {
        middleware: MiddlewareSet::new().with_chat(Count(Arc::clone(&count))),
        ..LoopConfig::default()
    };
    let client = client_of(&Server::whole(test_answer()));
    let client = ToolLoop::new(client, config).unwrap();
    let request = LoopRequest::new(vec![Message::user("hello world")], ChatOptions::default());
    let answer = run(async { client.run(request).finish().await.unwrap() });
    assert_eq!(answer.response.text(), "test");
    assert_eq!(count.load(Ordering::Relaxed), 1);
}

#[test]
fn test_cmc_function_invocation_limit_final_request_omits_tools() {
    let server = Server::new([
        whole_answer(answer(call(), json!({}))),
        whole_answer(test_answer()),
    ]);
    let mut config = LoopConfig::default();
    config.limits.model_calls = 1;
    let client = ToolLoop::new(client_of(&server), config).unwrap();
    let request = LoopRequest::new(
        vec![Message::user("hello world")],
        with_tools(vec![hello_world()]),
    );
    let answer = run(async { client.run(request).finish().await.unwrap() });
    let bodies = server.bodies();
    assert_eq!(bodies.len(), 2);
    assert!(bodies[0].get("tools").is_some());
    assert!(bodies[1].get("tools").is_none());
    assert_eq!(answer.response.text(), "test");
}
