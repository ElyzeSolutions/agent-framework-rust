//! Who may use the server.

use agent_framework_core::{Environment, StopToken};
use agent_framework_devui::access::SignIn;
use agent_framework_devui::{DevUi, Server};
use axum::body::Body;

use crate::site::{Reply, Site, request};

const TOKEN: &str = "s3cret";

async fn read(site: &Site, path: &str, token: &str) -> Reply {
    let request = request("GET", path).header("authorization", format!("Bearer {token}"));
    site.send(request.body(Body::empty()).unwrap()).await
}

fn build(devui: DevUi) -> Result<Server, String> {
    let server = devui.environment(Environment::empty()).build();
    server.map_err(|error| error.to_string())
}

fn token(server: &Server) -> Option<String> {
    server.token().map(|token| token.expose().to_owned())
}

#[tokio::test]
async fn test_devserver_requires_auth_by_default() {
    let site = Site::strict(DevUi::new());
    assert_eq!(site.get("/v1/entities").await.status, 401);
}

#[tokio::test]
async fn test_devserver_auth_can_be_explicitly_disabled() {
    let site = Site::strict(DevUi::new().sign_in(SignIn::Off));
    assert_eq!(site.get("/v1/entities").await.status, 200);
}

#[test]
fn test_devserver_rejects_non_loopback_no_auth() {
    for host in ["0.0.0.0", "devui.example"] {
        let error = build(DevUi::new().host(host).sign_in(SignIn::Off)).unwrap_err();
        assert!(
            error.contains("authentication cannot be disabled"),
            "{error}"
        );
    }
}

#[test]
fn test_devserver_rejects_non_loopback_without_explicit_token() {
    let error = build(DevUi::new().host("0.0.0.0")).unwrap_err();
    assert!(error.contains("DEVUI_AUTH_TOKEN or auth_token"), "{error}");
}

#[test]
fn test_devserver_allows_non_loopback_with_explicit_token() {
    let server = build(DevUi::new().host("0.0.0.0").token(TOKEN)).unwrap();
    assert_eq!(token(&server).as_deref(), Some(TOKEN));
}

#[test]
fn test_devserver_allows_non_loopback_with_env_token() {
    let environment = Environment::empty().with("DEVUI_AUTH_TOKEN", "env-s3cret");
    let devui = DevUi::new().host("0.0.0.0").environment(environment);
    assert_eq!(
        token(&devui.build().unwrap()).as_deref(),
        Some("env-s3cret")
    );
}

#[test]
fn test_devserver_allows_loopback_no_auth() {
    for host in ["127.0.0.1", "localhost"] {
        let server = build(DevUi::new().host(host).sign_in(SignIn::Off)).unwrap();
        assert_eq!(token(&server), None);
    }
}

#[test]
fn test_devserver_loopback_auth_auto_generates_token() {
    let first = token(&build(DevUi::new()).unwrap()).unwrap();
    let second = token(&build(DevUi::new()).unwrap()).unwrap();
    assert!(first.len() >= 32);
    assert_ne!(first, second);
}

/// A server of Python checks its rules when it begins to listen. Here nothing can listen before the check.
#[tokio::test]
async fn test_serve_rejects_non_loopback_no_auth() {
    let devui = DevUi::new().host("0.0.0.0").without_screen();
    let error = build(devui.sign_in(SignIn::Off)).unwrap_err();
    assert!(
        error.contains("authentication cannot be disabled"),
        "{error}"
    );
}

#[tokio::test]
async fn test_serve_rejects_non_loopback_without_explicit_token() {
    let error = build(DevUi::new().host("0.0.0.0").without_screen()).unwrap_err();
    assert!(error.contains("DEVUI_AUTH_TOKEN or auth_token"), "{error}");
}

#[tokio::test]
async fn test_serve_allows_non_loopback_with_explicit_token() {
    let devui = DevUi::new().host("0.0.0.0").port(9090).without_screen();
    let server = build(devui.token(TOKEN)).unwrap();
    assert_eq!(server.address(), "http://localhost:9090");
    // The listener of the test stays on the own computer.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let stop = StopToken::new();
    stop.stop("the test ends");
    server.serve_on(listener, stop).await.unwrap();
}

#[tokio::test]
async fn test_devserver_accepts_request_with_valid_bearer_token() {
    let site = Site::strict(DevUi::new().token(TOKEN));
    assert_eq!(read(&site, "/v1/entities", TOKEN).await.status, 200);
    assert_eq!(read(&site, "/v1/entities", "s3cre").await.status, 401);
}

#[tokio::test]
async fn test_meta_endpoint_requires_auth() {
    let site = Site::strict(DevUi::new().token(TOKEN));
    assert_eq!(site.get("/meta").await.status, 401);
    assert_eq!(
        read(&site, "/meta", TOKEN).await.json()["auth_required"],
        true
    );
}
