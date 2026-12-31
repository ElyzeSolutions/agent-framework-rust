//! Nothing that a program can log shows a secret or a part of a conversation.

use std::fmt::Write as _;

use agent_framework_anthropic::client::{AnthropicClient, AwsKeys, Environment, ExtraHeaders};
use agent_framework_anthropic::request::HostedMcpServer;
use agent_framework_anthropic::response::AnswerContext;
use agent_framework_core::Tool;
use agent_framework_core::types::ErrorKind;
use agent_framework_testkit::Logs;
use http::{HeaderMap, HeaderValue};
use serde_json::json;

use crate::requests::{Service, hello, open, prepare, send, with_tools};

const SECRET: &str = "s3cret";

fn headers() -> HeaderMap {
    HeaderMap::from_iter([("x-token".parse().unwrap(), HeaderValue::from_static(SECRET))])
}

#[test]
fn debug_shows_no_secret() {
    let server = HostedMcpServer::new(
        "crm",
        format!("https://user:{SECRET}@crm.example/?key={SECRET}"),
    );
    let server = server.authorization_token(SECRET);
    let mut shown = format!("{server:?}");
    let message = agent_framework_core::types::Message::user(SECRET);
    let options = with_tools(vec![Tool::from(server)]);
    let body = prepare(vec![message], options).unwrap();
    let mut context = AnswerContext::default();
    context.headers = headers();
    write!(shown, "{body:?}{context:?}").unwrap();
    write!(shown, "{:?}", ExtraHeaders(headers())).unwrap();
    let keys = AwsKeys::new(SECRET, SECRET).with_session_token(SECRET);
    write!(shown, "{keys:?}").unwrap();
    let service = Service::new();
    let own = service.clone();
    let builder = AnthropicClient::builder().environment(Environment::empty());
    let client = builder
        .model("m")
        .api_key(SECRET)
        .headers(headers())
        .base_url(format!("https://user:{SECRET}@proxy.example/?key={SECRET}"))
        .connect_with(|_| Ok(own))
        .build()
        .unwrap();
    write!(shown, "{client:?}{:?}", client.service()).unwrap();
    let _ = send(&client, hello(<_>::default()));
    write!(shown, "{:?}", service.request()).unwrap();
    assert!(!shown.contains(SECRET), "{shown}");
    assert!(shown.contains("x-token") && shown.contains("crm.example"));
    assert_eq!(service.request().headers["x-api-key"], SECRET);
}

#[test]
fn a_key_that_cannot_be_a_header_is_not_in_the_error() {
    let service = Service::new();
    let own = service.clone();
    let builder = AnthropicClient::builder().environment(Environment::empty());
    let builder = builder.model("m").api_key(format!("{SECRET}\n"));
    let client = builder.connect_with(|_| Ok(own)).build().unwrap();
    let error = send(&client, hello(<_>::default())).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidAuth);
    assert!(!format!("{error}{error:?}").contains(SECRET));
    assert_eq!(service.requests().len(), 0);
}

/// The warnings about options have their names and never their values.
#[test]
fn a_warning_has_no_value() {
    let logs = Logs::start();
    let options = open(json!({"seed": SECRET, "temperature": SECRET}));
    prepare(
        vec![agent_framework_core::types::Message::user("hi")],
        options,
    )
    .unwrap();
    let warnings = logs.warnings().join("\n");
    assert!(warnings.contains("seed") && warnings.contains("temperature"));
    assert!(!warnings.contains(SECRET));
}
