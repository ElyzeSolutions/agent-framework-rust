//! Connections of several calls, and their end.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use agent_framework_core::Values;
use agent_framework_core::types::JsonMap;
use agent_framework_testkit::in_time;
use futures_util::FutureExt as _;
use serde_json::json;
use tokio::join;

use crate::mcp_http::Response;
use crate::support::{call, caller, echo, texts};
use crate::toolboxes::{Remote, of};

const TOOL: &str = "get_weather";
const SKILL: &str = "skill://loopback-skill/SKILL.md";

#[tokio::test]
async fn test_same_call_id_overlaps_tool_and_skill_reads_without_freezing_bearer_tokens() {
    let remote = Remote::start().await;
    echo(&remote);
    let toolbox = remote.toolbox();
    let values = of("ann", "parallel-call");
    toolbox.tools(&values, None).await.unwrap();
    let (tool, skill) = (remote.hold("tools/call"), remote.hold("resources/read"));
    remote.sign_in.set_token("before-refresh");
    let first = call(&toolbox, TOOL, &values);
    let others = async {
        tool.arrival().await;
        remote.sign_in.set_token("after-refresh");
        let second = call(&toolbox, TOOL, &values);
        let resource = toolbox.server().read_resource(SKILL, &values);
        let release = async {
            tool.arrival().await;
            skill.arrival().await;
            tool.open();
            skill.open();
        };
        let (second, resource, ()) = join!(second, resource, release);
        resource.unwrap();
        second.unwrap()
    };
    let (first, second) = in_time(Box::pin(async { join!(first, others) })).await;
    assert_eq!(texts(&first.unwrap()), ["parallel-call"]);
    assert_eq!(texts(&second), ["parallel-call"]);
    let tokens = remote.headers("tools/call", "authorization");
    let bearer = |token| Some(format!("Bearer {token}"));
    assert_eq!(tokens, [bearer("before-refresh"), bearer("after-refresh")]);
    let token = remote.headers("resources/read", "authorization");
    assert_eq!(token, [bearer("after-refresh")]);
    assert_eq!(remote.http.calls("initialize").len(), 1);
}

#[tokio::test]
async fn test_cancelled_close_keeps_http_client_alive_until_owner_finishes() {
    for count in [1, 2] {
        let remote = Remote::start().await;
        let toolbox = remote.toolbox();
        let values = of("ann", "closing-call");
        toolbox.tools(&values, None).await.unwrap();
        let gate = remote.hold("tools/call");
        let calling = call(&toolbox, TOOL, &values);
        let closing = async {
            gate.arrival().await;
            for _ in 0..count {
                let dropped = Box::pin(toolbox.close()).now_or_never();
                assert_eq!(dropped, None);
            }
            tokio::task::yield_now().await;
            assert_eq!(remote.ends(), 0);
            gate.open();
        };
        let (result, ()) = in_time(Box::pin(async { join!(calling, closing) })).await;
        result.unwrap();
        // Nobody waits for the end any more, and it comes all the same.
        let ended = async {
            while remote.ends() == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        in_time(ended).await;
        assert_eq!(remote.ends(), 1);
        assert!(!toolbox.server().is_connected(&values).await.unwrap());
    }
}

#[tokio::test]
async fn test_principal_rebind_drains_operations_and_retires_http_state() {
    for id in ["shared-call", "another-call"] {
        let remote = Remote::start().await;
        let toolbox = remote.toolbox();
        let (ann, ben) = (of("ann", "shared-call"), of("ben", id));
        toolbox.tools(&ann, None).await.unwrap();
        let gate = remote.hold("tools/call");
        let first = call(&toolbox, TOOL, &ann);
        let second = async {
            gate.arrival().await;
            // The other person does not wait for the open call. Python has one connection, so there it waits.
            let second = call(&toolbox, TOOL, &ben);
            let release = async {
                gate.arrival().await;
                gate.open();
            };
            join!(second, release).0
        };
        let (first, second) = in_time(Box::pin(async { join!(first, second) })).await;
        first.unwrap();
        second.unwrap();
        assert_eq!(remote.http.calls("initialize").len(), 2);
        let sessions = remote.headers("tools/call", "mcp-session-id");
        assert_ne!(sessions[0], sessions[1]);
        for request in remote.http.seen() {
            assert_eq!(request.header("cookie"), None);
            // The platform finds the user with the id of the call.
            assert_eq!(request.header("x-agent-user-id"), None);
        }
    }
}

#[tokio::test]
async fn test_cancelled_principal_replacement_retires_unaccepted_client_and_reconnects() {
    let remote = Remote::start().await;
    let toolbox = remote.toolbox();
    let (ann, ben) = (of("ann", "shared"), of("ben", "shared"));
    toolbox.tools(&ann, None).await.unwrap();
    let gate = remote.hold("initialize");
    {
        let dropped = call(&toolbox, TOOL, &ben);
        tokio::select! {
            result = dropped => panic!("{result:?}"),
            () = gate.arrival() => {}
        }
    }
    assert_eq!(remote.http.calls("tools/call").len(), 0);
    gate.open();
    for values in [&of("cid", "shared"), &ann, &ben] {
        in_time(call(&toolbox, TOOL, values)).await.unwrap();
    }
    assert_eq!(remote.http.calls("tools/call").len(), 3);
}

/// The server does not know the session any more, one time.
fn lose_session_once(remote: &Remote) {
    let is_lost = AtomicBool::new(false);
    remote.answer("tools/call", move |request| {
        if is_lost.swap(true, Ordering::Relaxed) {
            return request.result(json!({"content": [{"type": "text", "text": caller(request)}]}));
        }
        Response::status(404)
    });
}

#[tokio::test]
async fn test_production_clients_reject_response_cookies_and_recover_with_fresh_state() {
    let remote = Remote::start().await;
    remote.answer("tools/list", |request| {
        let list = request.result(json!({"tools": [{"name": TOOL, "inputSchema": {}}]}));
        list.with("set-cookie", "synthetic-authority=private; Path=/")
    });
    lose_session_once(&remote);
    let toolbox = remote.toolbox();
    let values = of("ann", "call");
    let contents = in_time(call(&toolbox, TOOL, &values)).await.unwrap();
    assert_eq!(texts(&contents), ["call"]);
    let sessions = remote.headers("tools/call", "mcp-session-id");
    assert_ne!(sessions.first(), sessions.last());
    let sent = remote.http.seen();
    assert!(sent.iter().all(|it| it.header("cookie").is_none()));
}

#[tokio::test]
async fn test_toolbox_close_fences_recovery_before_waiting_for_its_barrier() {
    let remote = Remote::start().await;
    lose_session_once(&remote);
    let toolbox = remote.toolbox();
    let values = of("ann", "closing-call");
    toolbox.tools(&values, None).await.unwrap();
    let gate = remote.hold("tools/call");
    let calling = call(&toolbox, TOOL, &values);
    let closing = async {
        gate.arrival().await;
        let mut closing = Box::pin(toolbox.close());
        assert_eq!((&mut closing).now_or_never(), None, "it waits for the call");
        gate.open();
        closing.await;
    };
    let (_, ()) = in_time(Box::pin(async { join!(calling, closing) })).await;
    let count = remote.http.seen().len();
    // Nothing of the old connection goes on after the end.
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(remote.http.seen().len(), count);
    assert!(!toolbox.server().is_connected(&values).await.unwrap());
}

#[tokio::test]
async fn test_nested_operation_cannot_change_principal_with_identical_headers() {
    let remote = Remote::start().await;
    remote.answer("resources/read", |request| {
        let session = request.header("mcp-session-id").unwrap();
        request.result(json!({"contents": [{"uri": SKILL, "text": session}]}))
    });
    let toolbox = remote.toolbox();
    let read = async |user| {
        let values: Values = of(user, "shared");
        let result: JsonMap = toolbox
            .server()
            .read_resource(SKILL, &values)
            .await
            .unwrap();
        result["contents"][0]["text"].clone()
    };
    let (ann, ben) = in_time(Box::pin(async { join!(read("ann"), read("ben")) })).await;
    assert_ne!(ann, ben);
    assert_eq!((read("ann").await, read("ben").await), (ann, ben));
}

#[tokio::test]
async fn test_close_closes_owned_http_client() {
    let remote = Remote::start().await;
    let toolbox = remote.toolbox();
    toolbox.close().await;
    assert_eq!(remote.http.seen().len(), 0);
    toolbox.connect(&of("ann", "1")).await.unwrap();
    toolbox.close().await;
    assert_eq!(remote.ends(), 1);
    toolbox.close().await;
    assert_eq!(remote.ends(), 1);
}
