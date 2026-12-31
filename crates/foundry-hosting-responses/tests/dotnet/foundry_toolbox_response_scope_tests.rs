//! `FoundryToolboxResponseScopeTests.cs`: two callers at the same time have tools and connections of their own.

use serde_json::json;

use crate::boxes::{BROKEN, Eager, calling, host_with};
use crate::support::Caller;
use crate::toolboxes::{CALL_ID, Remote, ruled};

#[tokio::test]
async fn create_async_toolbox_clients_are_isolated_and_disposed_per_response_async() {
    let remote = Remote::start().await;
    remote.answer("tools/list", |request| {
        let name = match request.header(CALL_ID).unwrap() {
            "call-a" => "tool_for_call_a",
            "call-b" => "tool_for_call_b",
            _ => BROKEN,
        };
        request.result(json!({"tools": [ruled(name, "never".into())]}))
    });
    let gate = remote.hold("initialize");
    let agent = Eager::meeting(2);
    let caller = Caller::local(host_with(agent.clone(), [remote.toolbox()]));
    let [one, other] = ["call-a", "call-b"].map(|call_id| calling(&caller, call_id));
    let both = async {
        gate.arrival().await;
        gate.arrival().await;
        gate.open();
    };
    let (one, other, ()) = tokio::join!(one.say("Hello", false), other.say("Hello", false), both);
    one.complete();
    other.complete();
    let mut seen = agent.seen();
    seen.sort();
    assert_eq!(seen, [["tool_for_call_a"], ["tool_for_call_b"]]);
    let calls = remote.http.calls("tools/call");
    assert_eq!(calls.len(), 2);
    for call in calls {
        let id = call.header(CALL_ID).unwrap().replace('-', "_");
        assert_eq!(call.body["params"]["name"], format!("tool_for_{id}"));
    }
    assert_eq!(remote.ends(), 2);

    // A run that fails ends its connections too.
    let lost = calling(&caller, "call-failure");
    let fill = calling(&caller, "call-filler");
    let (lost, fill) = tokio::join!(lost.say("Hello", false), fill.say("Hello", false));
    lost.failure();
    fill.failure();
    assert_eq!(remote.http.calls("tools/call").len(), 2);
    assert_eq!(remote.ends(), 4);
}
