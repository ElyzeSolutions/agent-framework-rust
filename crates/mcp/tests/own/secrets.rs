//! The token of a person goes to the server and to no other place.

use std::time::Duration;

use agent_framework_core::types::JsonMap;
use agent_framework_core::{Session, ToolContext};
use agent_framework_mcp::{McpServer, McpToolset, Notice, OnDemand};
use serde_json::json;

use crate::support::fake::{FakeServer, tool};
use crate::support::http::{HttpServer, Response, legacy_start};
use crate::support::record::Recorder;
use crate::support::{find, run_with};
use crate::{run_of, sign_in, token};

const TOKEN: &str = "ann-very-secret";

#[tokio::test]
async fn a_token_is_in_no_log_span_session_or_error() {
    // The status and what the server does with the call.
    for status in [200, 400, 401, 403, 500] {
        let remote = HttpServer::start(move |request| {
            if let Some(start) = legacy_start(request) {
                return start;
            }
            if request.rpc() == "tools/list" {
                return request.result(json!({"tools": [tool("a")]}));
            }
            if status == 200 {
                return request.error(-32000, "it went wrong");
            }
            Response::status(status)
        })
        .await;
        // An address can have a secret too.
        let url = format!("{}/path-secret?key=query-secret", remote.url());
        let (recorder, _guard) = Recorder::start();
        let builder = McpServer::http("server", url).credentials(sign_in());
        let builder = builder.on_demand(OnDemand::default());
        let server = builder.traces_sensitive_data(true).build().unwrap();
        let session = Session::new();
        let toolset = McpToolset::new().server(server.clone());
        let values = run_of(TOKEN);
        let tools = toolset.tools(&values, Some(&session), &[]).await.unwrap();
        let context = || ToolContext {
            session: Some(session.clone()),
            values: values.clone(),
            ..ToolContext::default()
        };
        let load = find(&tools, "load_tool");
        run_with(load, json!({"tool": "a"}), context())
            .await
            .unwrap();
        let tools = server.tools(&values, Some(&session)).await.unwrap();
        let error = run_with(find(&tools, "a"), json!({}), context()).await;
        let error = error.unwrap_err();

        let calls = remote.calls("tools/call");
        let sent = calls[0].header("authorization").unwrap();
        assert_eq!(sent, format!("Bearer {TOKEN}"));
        let places = [
            ("log", recorder.everything()),
            ("session", serde_json::to_string(&session).unwrap()),
            ("error", format!("{error:?}")),
            ("debug", format!("{server:?} {toolset:?} {tools:?}")),
        ];
        for (place, text) in places {
            for secret in [TOKEN, "path-secret", "query-secret"] {
                assert!(!text.contains(secret), "{status}: {place}: {text}");
            }
        }
    }
}

/// The library `rmcp` writes the errors of the HTTP client into the log.
#[tokio::test]
async fn an_address_without_its_keys_is_in_the_log_of_a_failure() {
    let check = |port: u16, recorder: &Recorder, error: String| {
        let log = recorder.everything();
        for secret in ["user-secret", "path-secret", "query-secret"] {
            assert!(!log.contains(secret), "{log}");
            assert!(!error.contains(secret), "{error}");
        }
        // The place helps to find the reason.
        assert!(log.contains(&format!("http://127.0.0.1:{port}/")), "{log}");
    };
    let url = |port: u16| {
        format!("http://user-secret:user-secret@127.0.0.1:{port}/path-secret?key=query-secret")
    };

    // Nobody listens there any more.
    let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = closed.local_addr().unwrap().port();
    drop(closed);
    let (recorder, guard) = Recorder::start_with_libraries();
    let server = McpServer::http("server", url(port)).build().unwrap();
    let error = server.connect(&run_of(TOKEN)).await.unwrap_err();
    check(port, &recorder, format!("{error} {error:?}"));
    drop(guard);

    // It takes calls, but it refuses the stream for its own messages.
    let remote = HttpServer::start(|request| {
        if request.method == "GET" {
            return Response::status(400);
        }
        if request.rpc() == "tools/list" {
            return request.result(json!({"tools": [tool("a")]}));
        }
        let start = legacy_start(request).unwrap_or_else(|| Response::status(400));
        start.with("mcp-session-id", "1")
    })
    .await;
    let (recorder, _guard) = Recorder::start_with_libraries();
    let server = McpServer::http("server", url(remote.port)).build().unwrap();
    server.connect(&run_of(TOKEN)).await.unwrap();
    let is_told = async {
        while !recorder.everything().contains("common stream") {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(20), is_told)
        .await
        .unwrap();
    let error = server.call_tool("a", JsonMap::new(), &run_of(TOKEN)).await;
    let error = error.unwrap_err();
    check(remote.port, &recorder, format!("{error} {error:?}"));
}

/// The text of an error goes to the program and to the model.
#[tokio::test]
async fn a_server_that_repeats_the_token_in_an_error_does_not_bring_it_on() {
    let usual = "europe";
    for status in [200, 401, 403] {
        let remote = HttpServer::start(move |request| {
            if let Some(start) = legacy_start(request) {
                return start;
            }
            if request.rpc() == "tools/list" {
                return request.result(json!({"tools": [tool("a")]}));
            }
            let text = format!("no {TOKEN} in {usual}");
            if status == 200 {
                let mut answer = request.error(-32000, &text);
                answer.body = answer
                    .body
                    .replace("\"code\"", &format!(r#""data":["{text}"],"code""#));
                return answer;
            }
            let challenge =
                format!(r#"Bearer error="insufficient_scope", scope="{TOKEN}", a="{text}""#);
            Response::status(status).with("www-authenticate", &challenge)
        })
        .await;
        let (recorder, _guard) = Recorder::start();
        let region = http::HeaderValue::from_static("europe");
        let region = (http::HeaderName::from_static("x-region"), region);
        let server = McpServer::http("server", remote.url())
            .credentials(sign_in())
            .headers(http::HeaderMap::from_iter([region]))
            .traces_sensitive_data(true);
        let server = server.build().unwrap();
        let values = run_of(TOKEN);
        let call = server.call_tool("a", JsonMap::new(), &values);
        let error = call.await.unwrap_err();
        let text = format!("{error} {error:?}");
        assert!(text.contains("no *** in europe"), "{status}: {text}");
        let log = recorder.everything();
        assert!(
            !text.contains(TOKEN) && !log.contains(TOKEN),
            "{status}: {text} {log}"
        );
    }
}

#[tokio::test]
async fn a_server_that_repeats_the_token_in_its_log_lines_does_not_bring_it_into_the_log() {
    let fake = FakeServer::new().with_tools([tool("a")]);
    let builder = fake.builder().credentials(sign_in());
    let server = builder.traces_sensitive_data(true).build().unwrap();
    server.connect(&run_of(TOKEN)).await.unwrap();
    let (recorder, _guard) = Recorder::start();
    let lines = [
        json!(format!("got Bearer {TOKEN} from you")),
        json!({"headers": {"authorization": format!("Bearer {TOKEN}")}}),
        json!("x".repeat(1_000_000)),
    ];
    for data in lines {
        let level = "warning".to_owned();
        fake.tell(Notice::Log { level, data });
    }
    let warnings = recorder.warnings();
    assert_eq!(warnings.len(), 3);
    assert!(warnings[0].contains("got Bearer *** from you"));
    assert!(!warnings.concat().contains(TOKEN));
    assert!(warnings.concat().len() < 5000);
}

#[tokio::test]
async fn the_log_line_of_a_server_is_hidden_without_the_switch() {
    let fake = FakeServer::new();
    let server = fake.builder().build().unwrap();
    server.connect(&run_of(TOKEN)).await.unwrap();
    let (recorder, _guard) = Recorder::start();
    fake.tell(Notice::Log {
        level: "warning".to_owned(),
        data: json!("the diagnosis of a person"),
    });
    let warnings = recorder.warnings();
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("<hidden>"), "{warnings:?}");
    assert!(!recorder.everything().contains("diagnosis"));
}

#[tokio::test]
async fn a_run_without_a_sign_in_sends_nothing() {
    struct Nobody;
    impl agent_framework_mcp::Credentials for Nobody {
        fn headers<'a>(
            &'a self,
            _values: &'a agent_framework_core::Values,
        ) -> agent_framework_core::BoxFuture<
            'a,
            agent_framework_core::types::Result<agent_framework_mcp::CallHeaders>,
        > {
            Box::pin(async {
                let kind = agent_framework_core::types::ErrorKind::InvalidValue;
                Err(agent_framework_core::types::Error::new(
                    kind,
                    "nobody is signed in",
                ))
            })
        }
    }
    let fake = FakeServer::new().with_tools([tool("a")]);
    let builder = fake.builder().credentials(std::sync::Arc::new(Nobody));
    let server = builder.build().unwrap();
    let values = agent_framework_core::Values::new();
    let error = server.call_tool("a", JsonMap::new(), &values).await;
    assert_eq!(error.unwrap_err().message(), "nobody is signed in");
    assert!(server.tools(&values, None).await.is_err());
    assert_eq!((fake.connects(), fake.methods().len()), (0, 0));
}

#[tokio::test]
async fn a_fixed_header_does_not_replace_the_one_of_the_person() {
    let fake = FakeServer::new();
    let mut headers = http::HeaderMap::new();
    headers.insert("authorization", "Bearer shared".parse().unwrap());
    headers.insert("x-app", "chat".parse().unwrap());
    let builder = fake.builder().credentials(sign_in()).headers(headers);
    let server = builder.build().unwrap();
    let result = server.call_tool("a", JsonMap::new(), &run_of(TOKEN)).await;
    result.unwrap();
    let headers = &fake.seen("tools/call")[0].headers;
    assert_eq!(token(headers), TOKEN);
    assert_eq!(headers.get_all("authorization").iter().count(), 1);
    assert_eq!(headers["x-app"], "chat");
}
