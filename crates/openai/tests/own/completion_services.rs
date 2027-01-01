//! Other services with the Chat Completions API, and the ways to them.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{
    Content, Error, ErrorKind, JsonMap, Message, ReasoningContent, Result,
};
use agent_framework_core::{BoxFuture, ChatClient as _, ChatOptions, ChatRequest, Tool};
use agent_framework_openai::client::Environment;
use agent_framework_openai::completions::{
    CompletionBody, CompletionDialect, OpenAiChatCompletionClient,
    OpenAiChatCompletionClientBuilder, ReasoningField,
};
use agent_framework_openai::response::ServiceError;
use http::StatusCode;
use serde_json::{Value, json};

use crate::completions::{builder, client_with, completion, read_with, send, written};
use crate::requests::{Service, assistant, hello, map, whole, with_tools};

/// Variables that must not reach another service.
fn environment() -> Environment {
    [
        "OPENAI_API_KEY",
        "OPENAI_ORG_ID",
        "OPENAI_PROJECT_ID",
        "OPENAI_MODEL",
        "OPENAI_CHAT_COMPLETION_MODEL",
        "AZURE_OPENAI_API_KEY",
        "AZURE_OPENAI_MODEL",
    ]
    .into_iter()
    .fold(Environment::empty(), |all, name| all.with(name, "leaked"))
    .with("OPENAI_BASE_URL", "https://leaked.test/v1")
    .with("AZURE_OPENAI_ENDPOINT", "https://leaked.test")
}

fn other() -> OpenAiChatCompletionClientBuilder {
    OpenAiChatCompletionClient::builder()
        .environment(environment())
        .other_service("ollama", "http://localhost:11434/v1")
}

#[test]
fn another_service_gets_nothing_from_the_variables_of_openai() {
    let service = Service::with(StatusCode::OK, &completion(json!({"content": "hi"})));
    let seen = service.clone();
    let client = other().model("qwen3").connect_with(|_| Ok(service));
    let client = client.build().unwrap();
    assert_eq!(client.info().provider, "ollama");
    assert_eq!(client.service_url(), "http://localhost:11434/v1/");
    assert!(!format!("{client:?}").contains("leaked"));
    let answer = send(&client, whole(hello(ChatOptions::default()))).unwrap();
    assert_eq!(answer.text(), "hi");
    let sent = seen.request();
    assert_eq!(sent.path, "chat/completions");
    assert_eq!(seen.body()["model"], "qwen3");
    assert!(!sent.headers.contains_key("authorization"));
    let headers = format!("{:?}", sent.headers);
    assert!(!headers.contains("leaked"), "{headers}");
}

#[test]
fn another_service_can_have_a_key() {
    let service = Service::new();
    let seen = service.clone();
    let client = other().model("m").api_key("own-key");
    let client = client.connect_with(|_| Ok(service)).build().unwrap();
    let _ = send(&client, hello(ChatOptions::default()));
    assert_eq!(seen.request().headers["authorization"], "Bearer own-key");
}

/// The new addresses of Azure end with `/openai/v1`. They have no version, and the model is only in the body.
#[test]
fn the_new_address_of_azure_has_no_deployment() {
    let service = Service::new();
    let seen = service.clone();
    let builder = OpenAiChatCompletionClient::builder().environment(
        Environment::empty()
            .with(
                "AZURE_OPENAI_BASE_URL",
                "https://x.openai.azure.com/openai/v1",
            )
            .with("AZURE_OPENAI_API_KEY", "key")
            .with("AZURE_OPENAI_API_VERSION", "2024-10-21"),
    );
    let builder = builder.model("my-deployment");
    let client = builder.connect_with(|_| Ok(service)).build().unwrap();
    assert_eq!(client.info().provider, "azure.ai.openai");
    let _ = send(&client, hello(ChatOptions::default()));
    assert_eq!(seen.request().headers["authorization"], "Bearer key");
    assert_eq!(seen.request().path, "chat/completions");
    assert_eq!(seen.body()["model"], "my-deployment");
}

/// The model of one request is also its deployment.
#[test]
fn the_model_of_a_request_chooses_the_deployment() {
    let service = Service::new();
    let seen = service.clone();
    let builder = builder().model("one").api_key("key");
    let builder = builder.azure_endpoint("https://x.openai.azure.com");
    let client = builder.connect_with(|_| Ok(service)).build().unwrap();
    let options = ChatOptions {
        model: Some("two words".into()),
        ..ChatOptions::default()
    };
    let _ = send(&client, hello(options));
    let path = seen.request().path;
    assert_eq!(
        path,
        "deployments/two%20words/chat/completions?api-version=2024-12-01-preview"
    );
}

/// A service on this machine with an old API.
#[derive(Default)]
struct Local {
    loaded: Arc<Mutex<Vec<String>>>,
    is_broken: bool,
}

impl CompletionDialect for Local {
    fn before_request<'a>(&'a self, model: Option<&'a str>) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            if self.is_broken {
                return Err(Error::new(ErrorKind::ChatClient, "the model is not here"));
            }
            self.loaded.lock().unwrap().extend(model.map(str::to_owned));
            Ok(())
        })
    }

    fn service_tool(&self, _: JsonMap) -> Result<JsonMap> {
        Err(Error::new(ErrorKind::InvalidValue, "no tools here"))
    }

    fn finish(&self, body: &mut CompletionBody, _: &ChatRequest) -> Result<()> {
        if let Some(limit) = body.fields.remove("max_completion_tokens") {
            body.fields.insert("max_tokens".into(), limit);
        }
        Ok(())
    }

    fn explain(&self, error: Error) -> Error {
        let kind = error.kind();
        Error::new(kind, format!("Local: {}", error.message())).with_source(error)
    }
}

#[test]
fn a_dialect_works_before_and_after_a_request() {
    let service = Service::with(StatusCode::OK, &completion(json!({"content": "hi"})));
    let local = Local::default();
    let loaded = Arc::clone(&local.loaded);
    let builder = builder().model("phi").transport(service.clone());
    let client = builder.dialect(local).build().unwrap();
    let options = ChatOptions {
        max_tokens: Some(5),
        ..ChatOptions::default()
    };
    send(&client, whole(hello(options))).unwrap();
    assert_eq!(*loaded.lock().unwrap(), ["phi"]);
    assert_eq!(service.body()["max_tokens"], 5);
    assert!(service.body().get("max_completion_tokens").is_none());

    let tool = Tool::service(map(json!({"type": "x"})));
    let error = send(&client, hello(with_tools(vec![tool]))).unwrap_err();
    assert_eq!(error.message(), "no tools here");
    assert_eq!(service.requests().len(), 1);
}

#[test]
fn nothing_is_sent_when_the_model_cannot_be_loaded() {
    let service = Service::new();
    let builder = builder().model("phi").transport(service.clone());
    let local = Local {
        is_broken: true,
        ..Local::default()
    };
    let client = builder.dialect(local).build().unwrap();
    let error = send(&client, hello(ChatOptions::default())).unwrap_err();
    assert_eq!(error.message(), "the model is not here");
    assert!(service.requests().is_empty());
}

#[test]
fn a_dialect_can_change_the_text_of_each_error() {
    let refused = json!({"error": {"message": "bad"}});
    let cases = [
        Service::with(StatusCode::BAD_REQUEST, &refused),
        // The status says success, but the body is an error, whole and in a stream.
        Service::with(StatusCode::OK, &refused),
        Service::with_text(StatusCode::OK, format!("data: {refused}\n\n")),
        Service::with_text(StatusCode::OK, String::new()),
    ];
    for (place, service) in cases.into_iter().enumerate() {
        let builder = builder().model("phi").transport(service);
        let client = builder.dialect(Local::default()).build().unwrap();
        let request = hello(ChatOptions::default());
        let request = if place < 2 { whole(request) } else { request };
        let error = send(&client, request).unwrap_err();
        assert!(error.message().starts_with("Local: "), "{place}: {error}");
    }
}

#[test]
fn an_error_in_a_body_with_success_keeps_its_details() {
    let details = json!({"message": "too many", "code": 429});
    let error = read_with(ReasoningField("x"), &json!({"error": details})).unwrap_err();
    assert!(error.to_string().contains("too many"), "{error}");
    let cause: &ServiceError = error.downcast_ref().unwrap();
    assert_eq!(cause.code.as_deref(), Some("429"));
    assert_eq!(
        serde_json::from_slice::<Value>(&cause.body).unwrap(),
        details
    );
}

/// The reasoning goes back in the field where it came from, on the message with the call.
#[test]
fn the_field_of_a_reasoning_makes_a_round_trip() {
    let message = json!({
        "role": "assistant",
        "content": "Let me look.",
        "reasoning": "I need the tool.",
        "tool_calls": [{
            "id": "c1",
            "type": "function",
            "function": {"name": "f", "arguments": "{}"},
        }],
    });
    let answer = read_with(ReasoningField("reasoning"), &completion(message.clone()));
    let answer = answer.unwrap().messages;
    let shown = answer[0].contents[0].as_reasoning().unwrap();
    assert_eq!(shown.text.as_deref(), Some("I need the tool."));
    let client = client_with(ReasoningField("reasoning"));
    assert_eq!(written(&client, &answer), [message]);
}

/// The data of another service is no JSON. It is not sent, and it does not stop the request.
#[test]
fn a_reasoning_of_another_service_does_no_harm() {
    let reasoning = |text: Option<&str>| {
        Content::from(ReasoningContent {
            protected_data: Some("gAAAAB+x/=".into()),
            text: text.map(str::to_owned),
            ..ReasoningContent::default()
        })
    };
    let one = |dialect: ReasoningField, content| -> Vec<Value> {
        let message: Message = assistant(vec![content, Content::text("a")]);
        written(&client_with(dialect), &[message])
    };
    let field = ReasoningField("reasoning");
    assert_eq!(
        one(field, reasoning(None)),
        [json!({"role": "assistant", "content": "a"})]
    );
    assert_eq!(
        one(field, reasoning(Some("t"))),
        [json!({"role": "assistant", "content": "a", "reasoning": "t"})]
    );
}

/// The status says success, and the body does not.
#[test]
fn an_error_with_the_status_of_a_success_is_the_error() {
    let body = json!({"error": {"message": "The model is busy", "code": "busy"}});
    for body in [body.clone(), json!({"error": body["error"], "choices": []})] {
        let error = read_with(agent_framework_openai::request::OpenAi, &body).unwrap_err();
        assert!(error.message().contains("The model is busy"), "{error}");
    }
}
