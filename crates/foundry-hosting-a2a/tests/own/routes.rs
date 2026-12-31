//! Places, versions, and settings.

use std::sync::Arc;

use agent_framework_foundry_hosting::{FoundryServer, HostConfig, MemoryStateStores};
use agent_framework_testkit::ScriptedAgent;
use serde_json::json;

use crate::support::{Caller, answer, at_once, card, envelope, host, hosted, state, text};

fn caller() -> Caller {
    Caller::local(host(ScriptedAgent::saying("ok")))
}

/// The service sends the requests of the Invocations protocol to the second place. It has the same tasks.
#[tokio::test]
async fn both_places_have_the_same_tasks() {
    let first = caller();
    let mut second = first.clone();
    second.path = "/invocations/a2a".to_owned();
    let task = first.send(text("hello")).await;
    assert_eq!(state(&second.get(&task).await), "TASK_STATE_COMPLETED");
    assert_eq!(answer(&second.send(text("hello")).await), ["ok"]);
}

#[tokio::test]
async fn only_one_version_is_good() {
    let good = "1.0";
    let cases: [(&[&str], &str, Option<i64>); 9] = [
        (&[good], "", None),
        (&[], "?A2A-Version=1.0", None),
        (&[good], "?a2a-version=1.0", None),
        (&[good, good], "", None),
        // Without a version it is 0.3.
        (&[], "", Some(-32009)),
        (&["0.3"], "", Some(-32009)),
        (&["1.1"], "", Some(-32009)),
        (&[good, "0.3"], "", Some(-32602)),
        (&[good], "?A2A-Version=0.3", Some(-32602)),
    ];
    for (headers, query, expected) in cases {
        let mut caller = caller();
        caller.headers.remove("a2a-version");
        for version in headers {
            let version = http::HeaderValue::from_str(version).unwrap();
            caller.headers.append("a2a-version", version);
        }
        caller.path = format!("/a2a{query}");
        let answer = caller.call("ListTasks", json!({})).await;
        let code = answer["error"]["code"].as_i64();
        assert_eq!(code, expected, "{headers:?} {query} {answer}");
    }
}

#[tokio::test]
async fn a_wish_for_notifications_leaves_no_task() {
    let caller = caller();
    let mut params = at_once(&text("hello"));
    let push = json!({"url": "https://example.com"});
    params["configuration"]["taskPushNotificationConfig"] = push;
    assert_eq!(caller.error("SendMessage", params).await.0, -32003);
    let listed = caller.result("ListTasks", json!({})).await;
    assert_eq!(listed["tasks"], json!([]));
}

#[tokio::test]
async fn a_hostile_body_gets_an_error_of_the_protocol() {
    let caller = caller();
    let deep = format!("{}{}", "[".repeat(5000), "]".repeat(5000));
    for body in ["", "{", "[]", "null", &deep] {
        let (status, _, answer) = caller.post(body.to_owned()).await;
        assert_eq!(status, 200, "{answer}");
        assert!(answer.contains("\"error\""), "{answer}");
    }
    let (status, headers, _) = caller.post(" ".repeat(11 << 20)).await;
    assert_eq!(status, 413);
    assert_eq!(headers["x-platform-error-source"], "user");
    // A task id with any text is only not found.
    for id in ["../x", "", "%00", &"a".repeat(10_000)] {
        let answer = caller.call("GetTask", json!({"id": id})).await;
        assert!(answer.get("error").is_some(), "{answer}");
    }
    let (_, _, answer) = caller.post(envelope("Unknown", &json!({}))).await;
    assert!(answer.contains("-32601"), "{answer}");
}

#[test]
fn a_host_in_the_service_needs_its_state_and_its_name() {
    let new = || host(ScriptedAgent::saying("ok"));
    let with_state = || new().state(Arc::new(MemoryStateStores::new()));
    let without_name = HostConfig {
        agent_name: String::new(),
        ..hosted()
    };
    let refused = |config: HostConfig, host| {
        let error = FoundryServer::from(config).with(host).unwrap_err();
        error.message().to_owned()
    };
    assert!(refused(hosted(), new()).contains("its method `state`"));
    let text = refused(without_name, with_state());
    assert_eq!(
        text,
        "Hosted default task storage requires a Foundry agent identity."
    );
    assert!(FoundryServer::from(hosted()).with(with_state()).is_ok());
    let mut empty = card();
    empty.default_output_modes.clear();
    let agent = agent_framework_foundry_hosting::AgentSource::new(ScriptedAgent::saying("ok"));
    let host = agent_framework_foundry_hosting_a2a::A2AHost::new(agent.unwrap(), empty);
    assert!(refused(HostConfig::default(), host).contains("at least one default"));
}
