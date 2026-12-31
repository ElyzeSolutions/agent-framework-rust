//! A toolbox after its end.

use std::time::Duration;

use agent_framework_testkit::in_time;

use crate::support::call;
use crate::toolboxes::{Remote, of};

#[tokio::test]
async fn test_close_preserves_credential_for_reconnection() {
    let remote = Remote::start().await;
    remote.sign_in.set_token("reconnect-token");
    let limit = Duration::from_millis(200);
    let toolbox = remote.builder();
    let toolbox = toolbox.server(move |server| server.request_timeout(limit));
    let toolbox = toolbox.build().unwrap();
    let values = of("ann", "1");
    toolbox.connect(&values).await.unwrap();
    toolbox.close().await;
    call(&toolbox, "get_weather", &values).await.unwrap();
    let tokens = remote.headers("initialize", "authorization");
    let token = Some("Bearer reconnect-token".to_owned());
    assert_eq!(tokens, [token.clone(), token]);
    // The limit of the program holds for the new connection too.
    remote.silence("tools/call");
    let late = in_time(call(&toolbox, "get_weather", &values)).await;
    late.unwrap_err();
}

#[tokio::test]
async fn test_close_idempotent_with_reconnection() {
    let remote = Remote::start().await;
    let toolbox = remote.toolbox();
    toolbox.close().await;
    toolbox.close().await;
    toolbox.connect(&of("ann", "1")).await.unwrap();
    assert_eq!(remote.http.calls("initialize").len(), 1);
    toolbox.close().await;
}
