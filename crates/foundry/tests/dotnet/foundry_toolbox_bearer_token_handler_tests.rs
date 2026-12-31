//! `FoundryToolboxBearerTokenHandlerTests.cs`: the headers of a request to a toolbox, and where they go.

use agent_framework_core::types::Error;

use crate::mcp_http::{HttpServer, Response};
use crate::toolboxes::{CALL_ID, Remote, invoke, of};

#[tokio::test]
async fn send_async_forwards_connection_call_id_async() {
    let remote = Remote::start().await;
    let ann = of("ann", "call-abc");
    let tools = remote.toolbox().tools(&ann, None).await.unwrap();
    invoke(&tools[0], &ann).await.unwrap();
    for method in ["initialize", "tools/list", "tools/call"] {
        let ids = remote.headers(method, CALL_ID);
        assert_eq!(ids, [Some("call-abc".to_owned())], "{method}");
    }
    let mut seen = remote.http.seen().into_iter();
    assert!(seen.all(|request| request.header(CALL_ID) == Some("call-abc")));
}

#[tokio::test]
async fn send_async_omits_call_id_when_absent_async() {
    let nobody = agent_framework_core::Values::new();
    for values in [nobody, of("ann", ""), of("ann", "  ")] {
        let remote = Remote::start().await;
        remote.toolbox().connect(&values).await.unwrap();
        let seen = remote.http.seen();
        assert!(!seen.is_empty());
        assert!(seen.iter().all(|request| request.header(CALL_ID).is_none()));
    }
}

/// The other server gets nothing, whatever the toolbox answers.
async fn sends_nothing_away(
    answer: impl Fn(&str) -> Response + Send + Sync + 'static,
) -> (Remote, Error) {
    let away = HttpServer::start(|_| Response::status(500)).await;
    let url = away.url();
    let remote = Remote::start().await;
    for method in ["server/discover", "initialize"] {
        let response = answer(&url);
        remote.answer(method, move |_| response.clone());
    }
    let error = remote.toolbox().connect(&of("ann", "1")).await.unwrap_err();
    assert_eq!(away.seen().len(), 0);
    (remote, error)
}

#[tokio::test]
async fn toolbox_transport_server_selected_cross_origin_endpoint_does_not_receive_bearer_token_async()
 {
    let (remote, _) = sends_nothing_away(|away| {
        let mut response = Response::status(405).with("content-type", "text/event-stream");
        response.body = format!("event: endpoint\ndata: {away}\n\n");
        response
    })
    .await;
    // There is no fallback to the old way with `GET`, where the server names the address for the messages.
    let methods: Vec<_> = remote.http.seen().into_iter().map(|it| it.method).collect();
    assert!(methods.iter().all(|method| method == "POST"), "{methods:?}");
}

#[tokio::test]
async fn create_toolbox_primary_http_message_handler_disables_ambient_credential_flow() {
    sends_nothing_away(|away| Response::status(307).with("location", away)).await;
    // A cookie of the server does not come back to it.
    let remote = Remote::start().await;
    remote.answer("tools/list", |request| {
        let response = request.result(serde_json::json!({"tools": []}));
        response.with("set-cookie", "authority=private; Path=/")
    });
    let toolbox = remote.toolbox();
    toolbox.connect(&of("ann", "1")).await.unwrap();
    toolbox.reload(&of("ann", "1")).await.unwrap();
    let mut seen = remote.http.seen().into_iter();
    assert!(seen.all(|request| request.header("cookie").is_none()));
}

#[tokio::test]
async fn send_async_uses_configured_token_scope_async() {
    let remote = Remote::start().await;
    let scope = "https://ai.contoso.example/.default";
    let toolbox = remote.builder().token_scope(scope).build().unwrap();
    toolbox.connect(&of("ann", "1")).await.unwrap();
    let scopes = remote.sign_in.scopes();
    assert!(!scopes.is_empty() && scopes.iter().all(|one| one == scope));
}

#[tokio::test]
async fn send_async_non_retryable_status_code_returns_immediately_async() {
    // No status is tried again: the server can have done the work of a call.
    for status in [400, 403, 429, 500, 503] {
        let remote = Remote::start().await;
        let ann = of("ann", "1");
        let tools = remote.toolbox().tools(&ann, None).await.unwrap();
        remote.answer("tools/call", move |_| Response::status(status));
        invoke(&tools[0], &ann).await.unwrap_err();
        assert_eq!(remote.http.calls("tools/call").len(), 1, "{status}");
    }
}
