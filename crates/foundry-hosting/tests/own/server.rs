//! What the service expects from each container.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::StopToken;
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_foundry_hosting::{FoundryServer, HostConfig, request_context};
use agent_framework_testkit::{Logs, in_time};
use axum::Router;
use axum::body::Body;
use axum::response::Response;
use axum::routing::get;
use http::{Request, StatusCode};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tower::ServiceExt as _;

pub(crate) async fn read(response: Response) -> (StatusCode, Value) {
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 1 << 20).await;
    let body = serde_json::from_slice(&body.unwrap());
    (status, body.unwrap_or(Value::Null))
}

pub(crate) async fn post(router: &Router, path: &str, body: &Value) -> Response {
    let request = Request::post(path).header("content-type", "application/json");
    let request = request.body(Body::from(body.to_string())).unwrap();
    router.clone().oneshot(request).await.unwrap()
}

async fn ask(router: &Router, path: &str, headers: &[(&str, &str)]) -> Response {
    let request = headers
        .iter()
        .fold(Request::get(path), |all, (name, value)| {
            all.header(*name, *value)
        });
    let request = request.body(Body::empty()).unwrap();
    router.clone().oneshot(request).await.unwrap()
}

fn id(response: &Response) -> &str {
    response.headers()["x-request-id"].to_str().unwrap()
}

#[tokio::test]
async fn each_answer_has_an_id_and_the_name_of_the_software() {
    let server = FoundryServer::from(HostConfig::default());
    let server = server.with_version("my-agent/1.0").unwrap();
    let server = server.with_version("my-agent/1.0").unwrap();
    let router = server.into_router();
    let trace = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";
    let both = [("traceparent", trace), ("x-request-id", "mine")];
    let response = ask(&router, "/readiness", &both).await;
    assert_eq!(id(&response), "4bf92f3577b34da6a3ce929d0e0e4736");
    let software = response.headers()["x-platform-server"].to_str().unwrap();
    assert!(software.starts_with("agent-framework-rust/"));
    assert_eq!(software.matches("my-agent/1.0").count(), 1);
    let healthy = (StatusCode::OK, json!({"status": "healthy"}));
    assert_eq!(read(response).await, healthy);

    let response = ask(&router, "/nothing", &[("x-request-id", "mine")]).await;
    assert_eq!(
        (response.status(), id(&response)),
        (StatusCode::NOT_FOUND, "mine")
    );
    let long = "x".repeat(1000);
    for bad in [long.as_str(), "", " "] {
        let response = ask(&router, "/readiness", &[("x-request-id", bad)]).await;
        assert_eq!(id(&response).len(), 32);
    }
}

#[tokio::test]
async fn a_program_can_say_that_it_is_not_ready() {
    let server = FoundryServer::from(HostConfig::default()).with_readiness(|| false);
    let response = ask(&server.into_router(), "/readiness", &[]).await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn the_log_has_no_query_and_no_user() {
    let logs = Logs::start();
    let routes = Router::new().route(
        "/me",
        get(|request: axum::extract::Request| async move {
            let (parts, _) = request.into_parts();
            let context = request_context(&parts).unwrap();
            format!("{} {}", context.request_id, context.user_id.unwrap())
        }),
    );
    let server = FoundryServer::from(HostConfig::default()).with_routes(routes);
    let headers = [("x-request-id", "id-1"), ("x-agent-user-id", "ana")];
    let response = ask(&server.into_router(), "/me?token=secret", &headers).await;
    let body = axum::body::to_bytes(response.into_body(), 100).await;
    assert_eq!(body.unwrap(), "id-1 ana");
    let lines = logs.texts().join("\n");
    assert!(lines.contains("/me") && lines.contains("id-1"));
    assert!(!lines.contains("secret") && !lines.contains("ana"));
}

#[tokio::test]
async fn the_log_hides_the_text_of_an_error_of_the_program() {
    let logs = Logs::start();
    let server = FoundryServer::from(HostConfig::default()).on_shutdown(|| async {
        let text = "the secret of a person";
        Err(Error::new(ErrorKind::Storage, text))
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let stop = StopToken::new();
    stop.stop("the container ends");
    in_time(server.serve(listener, &stop)).await.unwrap();
    let lines = logs.texts().join("\n");
    assert!(lines.contains("A shutdown handler failed."), "{lines}");
    assert!(!lines.contains("secret"), "{lines}");
}

#[tokio::test]
async fn a_panic_becomes_a_general_error() {
    async fn broken() -> &'static str {
        panic!("private")
    }
    let routes = Router::new().route("/broken", get(broken));
    let server = FoundryServer::from(HostConfig::default()).with_routes(routes);
    let response = ask(&server.into_router(), "/broken", &[]).await;
    assert_eq!(response.headers()["x-platform-error-source"], "platform");
    let (status, body) = read(response).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(!body.to_string().contains("private"));
}

type Steps = Arc<Mutex<Vec<&'static str>>>;

fn quick() -> HostConfig {
    HostConfig {
        shutdown_timeout: Duration::from_millis(200),
        ..HostConfig::default()
    }
}

/// A server that writes its last steps down.
fn ending(steps: &Steps) -> FoundryServer {
    let step = |name| {
        let steps = Arc::clone(steps);
        move || async move {
            steps.lock().unwrap().push(name);
            Ok(())
        }
    };
    FoundryServer::from(quick())
        .on_cleanup(step("cleanup"))
        .on_shutdown(step("one"))
        .on_shutdown(|| async { Err(Error::new(ErrorKind::Agent, "broken")) })
        .on_shutdown(|| async { panic!("broken") })
        .on_shutdown(step("two"))
        .on_drain(step("drain"))
}

#[tokio::test]
async fn the_end_has_an_order_and_survives_failures() {
    let steps = Steps::default();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let stop = StopToken::new();
    stop.stop("test");
    in_time(ending(&steps).serve(listener, &stop))
        .await
        .unwrap();
    assert_eq!(*steps.lock().unwrap(), ["drain", "one", "two", "cleanup"]);
}

#[tokio::test]
async fn the_cleanup_runs_after_a_handler_that_hangs() {
    let steps = Steps::default();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let stop = StopToken::new();
    stop.stop("test");
    let server = ending(&steps).on_shutdown(std::future::pending);
    in_time(server.serve(listener, &stop)).await.unwrap();
    assert_eq!(steps.lock().unwrap().last(), Some(&"cleanup"));
}

/// A long request learns early that the server ends, and its caller still gets the answer.
#[tokio::test]
async fn open_requests_can_finish() {
    let server = FoundryServer::from(HostConfig::default());
    let stopping = server.stopping().clone();
    let (started, stop) = (StopToken::new(), StopToken::new());
    let begun = started.clone();
    let wait = move || {
        begun.stop("started");
        let stopping = stopping.clone();
        async move {
            let _ = stopping.stopped().await;
            "finished"
        }
    };
    let server = server.with_routes(Router::new().route("/wait", get(wait)));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let caller = async {
        let mut stream = TcpStream::connect(address).await.unwrap();
        let request = b"GET /wait HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n";
        stream.write_all(request).await.unwrap();
        let _ = started.stopped().await;
        stop.stop("test");
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        answer
    };
    let (served, answer) =
        in_time(async { tokio::join!(server.serve(listener, &stop), caller) }).await;
    served.unwrap();
    assert!(answer.ends_with("finished"));
}

/// A request that never ends does not keep the process alive.
#[tokio::test]
async fn a_request_that_hangs_does_not_stop_the_end() {
    let (started, stop) = (StopToken::new(), StopToken::new());
    let begun = started.clone();
    let hang = move || {
        begun.stop("started");
        std::future::pending::<&'static str>()
    };
    let server = FoundryServer::from(quick()).with_routes(Router::new().route("/", get(hang)));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut stream = TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    stream
        .write_all(b"GET / HTTP/1.1\r\nhost: x\r\n\r\n")
        .await
        .unwrap();
    let caller = async {
        let _ = started.stopped().await;
        stop.stop("test");
    };
    let (served, ()) = in_time(async { tokio::join!(server.serve(listener, &stop), caller) }).await;
    served.unwrap();
}

/// The address that `run` wants, from its error about a port that is not free.
async fn wanted_address(server: impl FnOnce(u16) -> FoundryServer) -> (String, u16) {
    let busy = TcpListener::bind("0.0.0.0:0").await.unwrap();
    let port = busy.local_addr().unwrap().port();
    // Some systems let a program take one address of a port that another socket has on all addresses.
    let _local = TcpListener::bind(("127.0.0.1", port)).await;
    let error = in_time(server(port).run()).await.unwrap_err();
    (error.to_string(), port)
}

#[tokio::test]
async fn only_the_service_opens_the_server_to_other_machines() {
    let config = |port, is_hosted| HostConfig {
        port,
        is_hosted,
        ..HostConfig::default()
    };
    let (error, port) = wanted_address(|port| config(port, false).into()).await;
    assert!(error.contains(&format!("127.0.0.1:{port}")), "{error}");
    let (error, port) = wanted_address(|port| config(port, true).into()).await;
    assert!(error.contains(&format!("0.0.0.0:{port}")), "{error}");
    let open = |port| FoundryServer::from(config(port, false)).with_address([0, 0, 0, 0]);
    let (error, port) = wanted_address(open).await;
    assert!(error.contains(&format!("0.0.0.0:{port}")), "{error}");
}
