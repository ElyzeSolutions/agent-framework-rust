//! The way to a project: its address, the login and the headers.

use agent_framework_core::telemetry::FreshProcess;
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_core::{ChatClient as _, ChatOptions, Environment, Values};
use agent_framework_foundry::FoundryChatClient;
use agent_framework_openai::client::{ExtraHeaders, token_from};
use agent_framework_openai::response::ServiceError;
use http::{HeaderMap, HeaderValue, StatusCode};
use serde_json::json;

use crate::foundry::{ENDPOINT, given, own, send};
use crate::requests::{Service, hello, run};

fn client(project: agent_framework_foundry::FoundryProject) -> FoundryChatClient {
    let builder = FoundryChatClient::builder().model("m").project(project);
    builder.build().unwrap()
}

fn agent_of(service: &Service) -> Option<String> {
    let headers = service.requests().pop().unwrap().headers;
    let agent = headers.get("user-agent")?.to_str().unwrap();
    Some(agent.to_owned())
}

#[test]
fn a_setting_comes_from_the_program_then_the_file_then_the_environment() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join(".env");
    std::fs::write(&file, "FOUNDRY_MODEL=file\n").unwrap();
    let environment = Environment::empty()
        .with("FOUNDRY_MODEL", "environment")
        .with("FOUNDRY_PROJECT_ENDPOINT", format!("{ENDPOINT}/"));
    let builder = || {
        FoundryChatClient::builder()
            .environment(environment.clone())
            .credential(token_from(|| async { Ok("t".to_owned()) }))
            .connect_with(|_| Ok(Service::new()))
    };
    let client = builder().build().unwrap();
    assert_eq!(client.model(), "environment");
    assert_eq!(client.project().endpoint(), Some(ENDPOINT));
    assert_eq!(builder().env_file(&file).build().unwrap().model(), "file");
    let client = builder().env_file(&file).model("program").build().unwrap();
    assert_eq!(client.model(), "program");
    let error = builder().model("").build().unwrap_err();
    assert!(error.message().contains("Model is required"), "{error}");
}

#[test]
fn a_token_is_asked_for_at_each_request_and_never_shown() {
    let service = Service::new();
    let project = own(&service).build().unwrap();
    let client = client(project.clone());
    assert!(service.requests().is_empty());
    for _ in 0..2 {
        send(&client, hello(ChatOptions::default())).unwrap();
    }
    let sent = service.requests();
    let tokens: Vec<_> = sent.iter().map(|it| &it.headers["authorization"]).collect();
    assert_eq!(tokens, ["Bearer secret-1", "Bearer secret-2"]);
    assert!(tokens.iter().all(|token| token.is_sensitive()));
    assert!(!format!("{project:?} {client:?}").contains("secret"));
}

#[test]
fn a_failed_login_is_an_error_of_the_client() {
    let refused = || async { Err("no account".into()) };
    let odd = || async { Ok("line\nbreak-secret".to_owned()) };
    let check = |error: Error, service: Service| {
        assert_eq!(error.kind(), ErrorKind::ChatClient);
        assert!(error.message().contains("failed to complete the prompt"));
        assert!(!format!("{error:?} {error}").contains("break-secret"));
        assert!(service.requests().is_empty());
    };
    let service = Service::new();
    let project = own(&service).credential(token_from(refused));
    let client_of_refused = client(project.build().unwrap());
    let error = send(&client_of_refused, hello(ChatOptions::default()));
    check(error.unwrap_err(), service);
    let service = Service::new();
    let project = own(&service).credential(token_from(odd)).build().unwrap();
    let error = send(&client(project), hello(ChatOptions::default()));
    check(error.unwrap_err(), service);
}

#[test]
fn headers_of_the_call_win_over_the_client_and_the_project() {
    let headers = |value| {
        let value = HeaderValue::from_static(value);
        HeaderMap::from_iter([(http::HeaderName::from_static("x-level"), value)])
    };
    let service = Service::new();
    let project = own(&service).headers(headers("project")).build().unwrap();
    let builder = FoundryChatClient::builder().model("m");
    let builder = builder.project(project.clone()).headers(headers("client"));
    let of_client = builder.build().unwrap();
    let mut request = hello(ChatOptions::default());
    request.call.values = Values::new().with(ExtraHeaders(headers("call")));
    send(&client(project), hello(ChatOptions::default())).unwrap();
    send(&of_client, hello(ChatOptions::default())).unwrap();
    send(&of_client, request).unwrap();
    let sent = service.requests();
    let levels: Vec<_> = sent.iter().map(|it| &it.headers["x-level"]).collect();
    assert_eq!(levels, ["project", "client", "call"]);
}

#[test]
fn the_environment_can_change_the_user_agent() {
    let _process = FreshProcess::start();
    let version = env!("CARGO_PKG_VERSION");
    let token = " (feat=v1.1000000000000)";
    for (name, value, expected) in [
        (
            "OTHER",
            "",
            Some(format!("agent-framework-rust/{version}{token}")),
        ),
        (
            "FOUNDRY_HOSTING_ENVIRONMENT",
            "production",
            Some(format!(
                "foundry-hosting/agent-framework-rust/{version}{token}"
            )),
        ),
        (
            "AGENT_FRAMEWORK_FEATURE_MASK_DISABLED",
            "TRUE",
            Some(format!("agent-framework-rust/{version}")),
        ),
        ("AGENT_FRAMEWORK_USER_AGENT_DISABLED", "1", None),
    ] {
        let service = Service::new();
        let environment = Environment::empty().with(name, value);
        let project = own(&service).environment(environment).build().unwrap();
        send(&client(project), hello(ChatOptions::default())).unwrap();
        assert_eq!(agent_of(&service), expected, "{name}");
    }
}

#[test]
fn a_stream_that_nobody_reads_is_no_use_of_a_feature() {
    let service = Service::new();
    let process = FreshProcess::start();
    let project = own(&service).build().unwrap();
    let client = client(project);
    drop(client.respond(hello(ChatOptions::default())));
    assert_eq!(process.token(), None);
    assert!(service.requests().is_empty());
    send(&client, hello(ChatOptions::default())).unwrap();
    assert_eq!(process.token().as_deref(), Some("v1.1000000000000"));
}

#[test]
fn a_project_gives_the_connection_string_of_its_traces() {
    let service = Service::with(
        StatusCode::OK,
        &json!({"value": [{"name": "app insights/1"}], "credentials": {"key": "Key=secret"}}),
    );
    let project = given(&service);
    let found = run(project.application_insights()).unwrap();
    assert_eq!(found.as_deref(), Some("Key=secret"));
    let [list, get] = <[_; 2]>::try_from(service.requests()).unwrap();
    assert_eq!(list.method, "GET");
    assert_eq!(get.method, "POST");
    assert_eq!(
        get.path,
        "connections/app%20insights%2F1/getConnectionWithCredentials?api-version=v1"
    );
}

#[test]
fn a_refusal_of_a_project_has_its_status() {
    let body = json!({"error": {"code": "Forbidden", "message": "no role"}});
    let service = Service::with(StatusCode::FORBIDDEN, &body);
    let error = run(given(&service).application_insights()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert!(error.message().contains("no role"), "{error}");
    let cause: &ServiceError = error.downcast_ref().unwrap();
    assert_eq!(cause.status, Some(StatusCode::FORBIDDEN));
    let service = Service::with_text(StatusCode::OK, "<html>".to_owned());
    let error = run(given(&service).application_insights()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
}

#[test]
fn a_project_address_with_a_secret_is_refused_or_not_shown() {
    let service = Service::new();
    let error = own(&service).endpoint("https://name:private@test.example/api");
    let error = error.build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(!format!("{error:?}").contains("private"), "{error:?}");
    let project = own(&service).endpoint("https://test.example/api?key=private");
    let project = project.build().unwrap();
    assert!(!format!("{project:?}").contains("private"), "{project:?}");
}
